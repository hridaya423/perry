//! HTTP line streaming, SSE parsing and the provider HTTP helpers (`HTTPStreaming.swift`).

use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::{Stream, StreamExt};
use perry_core::Date;
use tokio::sync::mpsc;
use url::Url;

use crate::cancel;
use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{EventStream, ModelEvent, ModelProviderError, ModelProviderErrorKind, ProviderId};

/// `URLRequest`: method, URL, headers (case-insensitive, set replaces), body and idle timeout.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequest {
    pub url: Url,
    pub method: String,
    headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
}

impl HttpRequest {
    pub fn new(url: Url) -> Self {
        Self { url, method: "GET".into(), headers: Vec::new(), body: None, timeout: Duration::from_secs(60) }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    /// `setValue(_:forHTTPHeaderField:)`.
    pub fn set_header(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.headers.iter_mut().find(|(key, _)| key.eq_ignore_ascii_case(name)) {
            Some(entry) => entry.1 = value,
            None => self.headers.push((name.to_owned(), value)),
        }
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn body_json(&self) -> Option<JsonValue> {
        self.body.as_deref().and_then(|body| JsonValue::parse(body).ok())
    }
}

/// `HTTPURLResponse`.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpResponse {
    pub url: Url,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

impl HttpResponse {
    pub fn new(url: Url, status: u16, headers: Vec<(String, String)>) -> Self {
        Self { url, status, headers }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

pub type LineStream = BoxStream<'static, Result<String, BrainError>>;

/// `HTTPLineStreaming`: a response head and its body as lines, delivered as they arrive.
#[async_trait]
pub trait HttpLineStreaming: Send + Sync {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError>;
    async fn preconnect(&self, url: &Url) {
        let _ = url;
    }
}

/// `URLSession.data(for:)`: a whole response body.
#[async_trait]
pub trait HttpDataLoading: Send + Sync {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError>;
}

#[async_trait]
impl HttpDataLoading for ReqwestLineStreaming {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        ReqwestLineStreaming::data(self, request).await
    }
}

/// Splits bytes into lines at `\n`, `\r` or `\r\n`, decoding each line as lossy UTF-8.
#[derive(Debug, Default, Clone)]
pub struct LineSplitter {
    line: Vec<u8>,
    previous_was_cr: bool,
}

impl LineSplitter {
    pub fn push(&mut self, byte: u8) -> Option<String> {
        if byte == b'\n' && self.previous_was_cr {
            self.previous_was_cr = false;
            return None;
        }
        self.previous_was_cr = byte == b'\r';
        if byte == b'\n' || byte == b'\r' {
            let line = String::from_utf8_lossy(&self.line).into_owned();
            self.line.clear();
            Some(line)
        } else {
            self.line.push(byte);
            None
        }
    }

    pub fn finish(&mut self) -> Option<String> {
        if self.line.is_empty() {
            return None;
        }
        let line = String::from_utf8_lossy(&self.line).into_owned();
        self.line.clear();
        Some(line)
    }
}

/// Turns a stream of byte chunks into lines as each chunk arrives.
pub fn split_lines<S, E>(chunks: S, idle: Option<Duration>) -> LineStream
where
    S: Stream<Item = Result<Vec<u8>, E>> + Send + 'static,
    E: std::fmt::Display,
{
    struct State<S> {
        chunks: std::pin::Pin<Box<S>>,
        splitter: LineSplitter,
        ready: std::collections::VecDeque<String>,
        done: bool,
    }
    let state =
        State { chunks: Box::pin(chunks), splitter: LineSplitter::default(), ready: Default::default(), done: false };
    futures::stream::unfold(state, move |mut state| async move {
        loop {
            if let Some(line) = state.ready.pop_front() {
                return Some((Ok(line), state));
            }
            if state.done {
                return None;
            }
            let next = match idle {
                Some(idle) => match tokio::time::timeout(idle, state.chunks.next()).await {
                    Ok(next) => next,
                    Err(_) => {
                        state.done = true;
                        return Some((Err(BrainError::other("The request timed out.")), state));
                    }
                },
                None => state.chunks.next().await,
            };
            match next {
                Some(Ok(bytes)) => {
                    for byte in bytes {
                        if let Some(line) = state.splitter.push(byte) {
                            state.ready.push_back(line);
                        }
                    }
                }
                Some(Err(error)) => {
                    state.done = true;
                    return Some((Err(BrainError::other(error.to_string())), state));
                }
                None => {
                    state.done = true;
                    if let Some(line) = state.splitter.finish() {
                        state.ready.push_back(line);
                    }
                }
            }
        }
    })
    .boxed()
}

/// `URLSessionLineStreaming` on reqwest with rustls: tokens reach the caller as the server sends them.
#[derive(Clone)]
pub struct ReqwestLineStreaming {
    client: reqwest::Client,
}

impl Default for ReqwestLineStreaming {
    fn default() -> Self {
        Self::new(reqwest::Client::new())
    }
}

impl ReqwestLineStreaming {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }

    pub fn shared() -> Self {
        static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
        Self::new(CLIENT.get_or_init(reqwest::Client::new).clone())
    }

    fn build(&self, request: &HttpRequest) -> Result<reqwest::RequestBuilder, BrainError> {
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|_| BrainError::other(format!("unsupported HTTP method {}", request.method)))?;
        let mut builder = self.client.request(method, request.url.clone());
        for (name, value) in request.headers() {
            builder = builder.header(name, value);
        }
        if let Some(body) = &request.body {
            builder = builder.body(body.clone());
        }
        Ok(builder)
    }

    /// `URLSession.data(for:)`: the whole body.
    pub async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        let timeout = request.timeout;
        let response = tokio::time::timeout(timeout, self.build(&request)?.send())
            .await
            .map_err(|_| BrainError::other("The request timed out."))?
            .map_err(network_error)?;
        let head = head(&response);
        let body = tokio::time::timeout(timeout, response.bytes())
            .await
            .map_err(|_| BrainError::other("The request timed out."))?
            .map_err(network_error)?;
        Ok((head, body.to_vec()))
    }
}

fn head(response: &reqwest::Response) -> HttpResponse {
    HttpResponse {
        url: response.url().clone(),
        status: response.status().as_u16(),
        headers: response
            .headers()
            .iter()
            .map(|(name, value)| (name.as_str().to_owned(), String::from_utf8_lossy(value.as_bytes()).into_owned()))
            .collect(),
    }
}

fn network_error(error: reqwest::Error) -> BrainError {
    BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Network, "http", error.to_string()))
}

#[async_trait]
impl HttpLineStreaming for ReqwestLineStreaming {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let timeout = request.timeout;
        let response = tokio::time::timeout(timeout, self.build(&request)?.send())
            .await
            .map_err(|_| BrainError::other("The request timed out."))?
            .map_err(network_error)?;
        let head = head(&response);
        let chunks = response.bytes_stream().map(|chunk| chunk.map(|bytes| bytes.to_vec()));
        Ok((head, split_lines(chunks, Some(timeout))))
    }

    async fn preconnect(&self, url: &Url) {
        let mut request = HttpRequest::new(url.clone());
        request.method = "HEAD".into();
        request.timeout = Duration::from_secs(5);
        let _ = self.data(request).await;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// `SSEParser`.
#[derive(Debug, Default, Clone)]
pub struct SseParser {
    data_lines: Vec<String>,
    event_name: Option<String>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, line: &str) -> Option<SseEvent> {
        if line.starts_with(':') {
            return None;
        }
        if line.is_empty() {
            return self.dispatch();
        }
        if let Some(colon) = line.find(':') {
            let field = &line[..colon];
            let value = &line[colon + 1..];
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "data" => self.data_lines.push(value.to_owned()),
                "event" => self.event_name = Some(value.to_owned()),
                _ => {}
            }
        } else {
            self.data_lines.push(line.to_owned());
        }
        None
    }

    pub fn finish(&mut self) -> Option<SseEvent> {
        self.dispatch()
    }

    fn dispatch(&mut self) -> Option<SseEvent> {
        if self.data_lines.is_empty() {
            self.event_name = None;
            return None;
        }
        let event = SseEvent { event: self.event_name.take(), data: self.data_lines.join("\n") };
        self.data_lines.clear();
        Some(event)
    }
}

/// The sending half of an [`event_stream`], as `AsyncThrowingStream.Continuation`.
pub struct EventSink<T = ModelEvent> {
    sender: mpsc::UnboundedSender<Result<T, BrainError>>,
}

impl<T> Clone for EventSink<T> {
    fn clone(&self) -> Self {
        Self { sender: self.sender.clone() }
    }
}

impl<T> EventSink<T> {
    pub fn new(sender: mpsc::UnboundedSender<Result<T, BrainError>>) -> Self {
        Self { sender }
    }

    pub fn send(&self, event: T) {
        let _ = self.sender.send(Ok(event));
    }

    pub fn fail(&self, error: BrainError) {
        let _ = self.sender.send(Err(error));
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

/// A receiver that owns the producing task: dropping it cancels and aborts the producer.
pub struct OwnedReceiver<T> {
    receiver: mpsc::UnboundedReceiver<Result<T, BrainError>>,
    _task: cancel::TaskHandle<()>,
}

impl<T> Stream for OwnedReceiver<T> {
    type Item = Result<T, BrainError>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.receiver.poll_recv(cx)
    }
}

/// `BrainHTTP.eventStream`: runs `body` in its own task; its error, if any, ends the stream.
pub fn event_stream<F, Fut>(body: F) -> EventStream
where
    F: FnOnce(EventSink) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), BrainError>> + Send + 'static,
{
    generic_stream(body).boxed()
}

pub fn generic_stream<T, F, Fut>(body: F) -> OwnedReceiver<T>
where
    T: Send + 'static,
    F: FnOnce(EventSink<T>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), BrainError>> + Send + 'static,
{
    let (sender, receiver) = mpsc::unbounded_channel();
    let sink = EventSink::new(sender);
    let task = cancel::spawn(async move {
        if let Err(error) = body(sink.clone()).await {
            sink.fail(error);
        }
    });
    OwnedReceiver { receiver, _task: task }
}

/// Foundation `URL` operations on the `url` crate.
pub mod urls {
    use url::Url;

    /// `lastPathComponent`.
    pub fn last_path_component(url: &Url) -> String {
        let path = url.path();
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return "/".into();
        }
        trimmed.rsplit('/').next().unwrap_or_default().to_owned()
    }

    /// `appendingPathComponent`.
    pub fn appending_path(url: &Url, component: &str) -> Url {
        let mut result = url.clone();
        let base = url.path().trim_end_matches('/').to_owned();
        let component = component.trim_start_matches('/');
        result.set_path(&format!("{base}/{component}"));
        result
    }

    /// `URL.isLoopback`: `localhost`, `::1` or any host that starts with `127.`.
    pub fn is_loopback(url: &Url) -> bool {
        let Some(host) = url.host_str() else { return false };
        let host = host.trim_start_matches('[').trim_end_matches(']').to_lowercase();
        host == "localhost" || host == "::1" || host.starts_with("127.")
    }

    /// `URL.path`: percent-decoded.
    pub fn path(url: &Url) -> String {
        percent_decode(url.path())
    }

    pub fn percent_decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%'
                && index + 2 < bytes.len()
                && let Some(byte) = std::str::from_utf8(&bytes[index + 1..index + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(byte);
                index += 3;
                continue;
            }
            out.push(bytes[index]);
            index += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// `URLComponents.queryItems`: name and decoded value pairs.
    pub fn query_items(url: &Url) -> Vec<(String, Option<String>)> {
        let Some(query) = url.query() else { return Vec::new() };
        query
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((name, value)) => (percent_decode(name), Some(percent_decode(value))),
                None => (percent_decode(pair), None),
            })
            .collect()
    }
}

/// `BrainHTTP`.
pub mod brain_http {
    use super::*;

    pub async fn require_success(
        response: &HttpResponse,
        mut lines: LineStream,
        provider: &ProviderId,
    ) -> Result<LineStream, BrainError> {
        if response.is_success() {
            return Ok(lines);
        }
        let mut body = Vec::new();
        while let Some(line) = lines.next().await {
            body.extend_from_slice(line?.as_bytes());
            body.push(b'\n');
            if body.len() > 8 * 1024 {
                break;
            }
        }
        Err(BrainError::Provider(error(response, &body, provider)))
    }

    pub fn error(response: &HttpResponse, body: &[u8], provider: &ProviderId) -> ModelProviderError {
        let mut message = perry_core::text::trim(&String::from_utf8_lossy(body)).to_owned();
        for _ in 0..3 {
            let Ok(payload) = JsonValue::parse(message.as_bytes()) else { break };
            let detail = payload.at("error").at("message").str().or_else(|| payload.at("error").str());
            match detail {
                Some(detail) if !detail.is_empty() && detail != message => message = detail.to_owned(),
                _ => break,
            }
        }
        let detail = if message.is_empty() {
            format!("HTTP {}", response.status)
        } else {
            format!("HTTP {}: {message}", response.status)
        };
        let kind = match response.status {
            401 | 403 => ModelProviderErrorKind::Unauthenticated,
            429 => ModelProviderErrorKind::RateLimited { reset_at: reset_at(response) },
            status => ModelProviderErrorKind::Http(status as i64),
        };
        ModelProviderError::new(kind, provider.clone(), detail)
    }

    fn reset_at(response: &HttpResponse) -> Option<Date> {
        for name in ["retry-after", "x-ratelimit-reset-requests"] {
            if let Some(seconds) = response.header(name).and_then(|value| value.trim().parse::<f64>().ok()) {
                return Some(Date::now().adding(seconds));
            }
        }
        None
    }

    pub fn endpoint(base_url: &Url, path: &str, query: &[(&str, &str)]) -> Result<Url, BrainError> {
        perry_core::network_endpoint_policy::require_safe(base_url.as_str())?;
        let suffix =
            if urls::last_path_component(base_url) == "v1" && path.starts_with("v1/") { &path[3..] } else { path };
        let mut url = urls::appending_path(base_url, suffix);
        if !query.is_empty() {
            let encoded = query
                .iter()
                .map(|(name, value)| format!("{}={}", encode_query(name), encode_query(value)))
                .collect::<Vec<_>>()
                .join("&");
            url.set_query(Some(&encoded));
        }
        Ok(url)
    }

    fn encode_query(text: &str) -> String {
        let mut out = String::new();
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~!$'()*,;:@/?".contains(&byte) {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }

    pub fn post(base_url: &Url, path: &str, query: &[(&str, &str)]) -> Result<HttpRequest, BrainError> {
        let mut request = HttpRequest::new(endpoint(base_url, path, query)?);
        request.method = "POST".into();
        request.set_header("Content-Type", "application/json");
        request.set_header("Accept", "application/json");
        request.timeout = Duration::from_secs(120);
        Ok(request)
    }
}
