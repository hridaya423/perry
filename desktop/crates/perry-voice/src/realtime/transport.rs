use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures::stream::{SplitSink, SplitStream};
use futures::{SinkExt, StreamExt};
use perry_core::network_endpoint_policy::{require_safe, scheme_and_host};
use serde_json::{Map, Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use tokio_util::sync::CancellationToken;

use super::models::{RealtimeError, RealtimeVoiceConfiguration, RealtimeVoiceError, RealtimeVoiceProtocolMode};
use super::pipeline::RealtimeVoiceTransport;
use super::responses::{
    RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceTransportCorrelation,
    RealtimeVoiceTransportEvent,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const CLOSED_MESSAGE: &str = "The realtime voice connection is closed.";
const INVALID_ENDPOINT_MESSAGE: &str = "The realtime voice endpoint is not a valid WebSocket URL.";
const INVALID_KEY_MESSAGE: &str = "The realtime voice key contains characters a request header cannot carry.";
const CLOSE_BUDGET: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    did_resume: bool,
    input_has_audio: bool,
    correlation: RealtimeVoiceTransportCorrelation,
    unechoed_response_metadata: Option<BTreeMap<String, String>>,
}

/// The realtime voice WebSocket for OpenAI, xAI Grok and OpenAI-compatible
/// endpoints. The API key goes only into the `Authorization` header of the
/// upgrade request; it is never logged, formatted or put in an error.
pub struct OpenAiCompatibleRealtimeVoiceTransport {
    configuration: RealtimeVoiceConfiguration,
    api_key: String,
    mode: RealtimeVoiceProtocolMode,
    state: RefCell<State>,
    sink: tokio::sync::Mutex<Option<SplitSink<Socket, Message>>>,
    stream: tokio::sync::Mutex<Option<SplitStream<Socket>>>,
    closed: CancellationToken,
}

impl fmt::Debug for OpenAiCompatibleRealtimeVoiceTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleRealtimeVoiceTransport")
            .field("configuration", &self.configuration)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatibleRealtimeVoiceTransport {
    pub fn new(configuration: RealtimeVoiceConfiguration, api_key: impl Into<String>) -> Self {
        let mode = Self::mode(&configuration);
        Self {
            configuration,
            api_key: api_key.into(),
            mode,
            state: RefCell::default(),
            sink: tokio::sync::Mutex::new(None),
            stream: tokio::sync::Mutex::new(None),
            closed: CancellationToken::new(),
        }
    }

    pub fn mode(configuration: &RealtimeVoiceConfiguration) -> RealtimeVoiceProtocolMode {
        if configuration.protocol_mode != RealtimeVoiceProtocolMode::Automatic {
            return configuration.protocol_mode;
        }
        let host = scheme_and_host(&configuration.endpoint).1.unwrap_or_default();
        if host.contains("api.openai.com") {
            RealtimeVoiceProtocolMode::OpenAiGa
        } else if host.contains("api.x.ai") {
            RealtimeVoiceProtocolMode::Grok
        } else {
            RealtimeVoiceProtocolMode::Compatible
        }
    }

    /// The upgrade request: Grok names the model in the query, every mode sends
    /// the key as a bearer token, and only the explicit beta mode sends
    /// `OpenAI-Beta`. The authorization header is marked sensitive.
    pub fn request(configuration: &RealtimeVoiceConfiguration, api_key: &str) -> Result<Request, RealtimeError> {
        let mut url = configuration.endpoint.clone();
        if Self::mode(configuration) == RealtimeVoiceProtocolMode::Grok && !has_query_item(&url, "model") {
            url = append_query_item(&url, "model", &configuration.model);
        }
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| RealtimeError::Transport(INVALID_ENDPOINT_MESSAGE.into()))?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {api_key}"))
            .map_err(|_| RealtimeError::Transport(INVALID_KEY_MESSAGE.into()))?;
        authorization.set_sensitive(true);
        request.headers_mut().insert("Authorization", authorization);
        if configuration.protocol_mode == RealtimeVoiceProtocolMode::OpenAiBeta {
            request.headers_mut().insert("OpenAI-Beta", HeaderValue::from_static("realtime=v1"));
        }
        Ok(request)
    }

    fn redact(&self, text: &str) -> String {
        if self.api_key.is_empty() { text.to_owned() } else { text.replace(&self.api_key, "[redacted]") }
    }

    fn socket_error(&self, error: impl fmt::Display) -> RealtimeError {
        RealtimeError::Transport(self.redact(&error.to_string()))
    }

    fn handshake_error(&self, error: tokio_tungstenite::tungstenite::Error) -> RealtimeError {
        let body = match &error {
            tokio_tungstenite::tungstenite::Error::Http(response) => {
                response.body().as_deref().map(|body| String::from_utf8_lossy(body).trim().to_owned())
            }
            _ => None,
        };
        match body.filter(|body| !body.is_empty()) {
            Some(body) => self.socket_error(format!("{error}: {body}")),
            None => self.socket_error(error),
        }
    }

    async fn send(&self, payload: Value) -> Result<(), RealtimeError> {
        let text = serde_json::to_string(&sorted(payload)).map_err(|error| self.socket_error(error))?;
        let mut sink = self.sink.lock().await;
        let Some(sink) = sink.as_mut().filter(|_| !self.closed.is_cancelled()) else {
            return Err(RealtimeError::Transport(CLOSED_MESSAGE.into()));
        };
        tokio::select! {
            result = sink.send(Message::Text(Utf8Bytes::from(text))) => result.map_err(|error| self.socket_error(error)),
            () = self.closed.cancelled() => Err(RealtimeError::Transport(CLOSED_MESSAGE.into())),
        }
    }

    async fn request_response(&self, request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        match self.mode {
            RealtimeVoiceProtocolMode::OpenAiGa => {
                self.send(json!({
                    "type": "response.create",
                    "response": {"output_modalities": ["audio"], "metadata": request.metadata()},
                }))
                .await
            }
            RealtimeVoiceProtocolMode::OpenAiBeta | RealtimeVoiceProtocolMode::Compatible => {
                self.send(json!({
                    "type": "response.create",
                    "response": {"modalities": ["audio", "text"], "metadata": request.metadata()},
                }))
                .await
            }
            RealtimeVoiceProtocolMode::Grok => {
                self.state.borrow_mut().unechoed_response_metadata = Some(request.metadata());
                self.send(json!({"type": "response.create"})).await
            }
            RealtimeVoiceProtocolMode::Automatic => Ok(()),
        }
    }

    pub fn decode_event(&self, data: &[u8]) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        let Ok(Value::Object(payload)) = serde_json::from_slice::<Value>(data) else {
            return Err(RealtimeVoiceError::MalformedProviderMessage.into());
        };
        let string = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_owned);
        let kind = string("type").unwrap_or_default().to_lowercase();
        let response_id = string("response_id");
        let item_id = string("item_id");
        let correlation = |state: &State| state.correlation.transcript_correlation(item_id.as_deref());
        let non_empty = |value: Option<String>| value.filter(|text| !text.is_empty());
        use RealtimeVoiceTransportEvent as Event;
        Ok(match kind.as_str() {
            "session.updated" | "session.created" => Event::SessionReady,
            "input_audio_buffer.speech_started" => Event::SpeechStarted,
            "input_audio_buffer.speech_stopped" => Event::SpeechStopped,
            "input_audio_buffer.committed" => {
                let mut state = self.state.borrow_mut();
                if state.correlation.acknowledge(item_id.as_deref()).is_none() && state.correlation.is_at_capacity() {
                    Event::Error(RealtimeVoiceError::InputCorrelationLimitReached.to_string())
                } else {
                    Event::Ignored
                }
            }
            kind if kind.contains("error") => {
                let message = payload.get("error").and_then(|error| error.get("message")).and_then(Value::as_str);
                Event::Error(self.redact(message.unwrap_or("The voice service reported a problem.")))
            }
            "response.created" => {
                let response = payload.get("response");
                let mut metadata = string_metadata(response.and_then(|response| response.get("metadata")));
                if self.mode == RealtimeVoiceProtocolMode::Grok && metadata.is_none() {
                    metadata = self.state.borrow_mut().unechoed_response_metadata.take();
                }
                Event::ResponseStarted(response_identifier(response).or(response_id), metadata)
            }
            "response.done" | "response.completed" => {
                Event::ResponseFinished(response_identifier(payload.get("response")).or(response_id))
            }
            "response.cancelled" | "response.canceled" | "response.interrupted" => {
                Event::ResponseInterrupted(response_id)
            }
            "response.output_audio.delta" | "response.audio.delta" => {
                match string("delta").and_then(|encoded| BASE64.decode(encoded).ok()) {
                    Some(decoded) => Event::Audio(decoded, response_id),
                    None => Event::Ignored,
                }
            }
            "conversation.item.input_audio_transcription.updated" => {
                match non_empty(string("transcript").or_else(|| string("delta"))) {
                    Some(text) => Event::TranscriptDelta(text, correlation(&self.state.borrow())),
                    None => Event::Ignored,
                }
            }
            "conversation.item.input_audio_transcription.delta" | "input_audio_transcription.delta" => {
                match non_empty(string("delta")) {
                    Some(text) => Event::TranscriptDelta(text, correlation(&self.state.borrow())),
                    None => Event::Ignored,
                }
            }
            "conversation.item.input_audio_transcription.failed" | "input_audio_transcription.failed" => {
                Event::TranscriptFinal(String::new(), correlation(&self.state.borrow()))
            }
            "conversation.item.input_audio_transcription.completed" | "input_audio_transcription.completed" => {
                match string("transcript") {
                    Some(text) => Event::TranscriptFinal(text, correlation(&self.state.borrow())),
                    None => Event::Ignored,
                }
            }
            "response.output_audio_transcript.delta" | "response.audio_transcript.delta" | "response.text.delta" => {
                match non_empty(string("delta")) {
                    Some(text) => Event::AssistantTranscriptDelta(text, response_id),
                    None => Event::Ignored,
                }
            }
            "response.output_audio_transcript.done" | "response.audio_transcript.done" | "response.text.done" => {
                match non_empty(string("transcript").or_else(|| string("text"))) {
                    Some(text) => Event::AssistantTranscriptFinal(text, response_id),
                    None => Event::Ignored,
                }
            }
            _ => Event::Ignored,
        })
    }

    #[doc(hidden)]
    pub fn prepare_response_fixture(&self, request: &RealtimeVoiceResponseRequest) {
        self.state.borrow_mut().unechoed_response_metadata = Some(request.metadata());
    }

    #[doc(hidden)]
    pub fn prepare_commit_fixture(&self, tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        if self.state.borrow_mut().correlation.enqueue_commit(tag) {
            Ok(())
        } else {
            Err(RealtimeVoiceError::InputCorrelationLimitReached.into())
        }
    }

    pub fn session_update_payload(&self) -> Value {
        let configuration = &self.configuration;
        let input_format = json!({"type": "audio/pcm", "rate": 24_000});
        let mut transcription = Map::new();
        transcription.insert("model".into(), json!(configuration.transcription_model));
        if let Some(language) = &configuration.input_language {
            transcription.insert("language".into(), json!(language));
        }
        match self.mode {
            RealtimeVoiceProtocolMode::OpenAiGa => json!({
                "type": "session.update",
                "session": {
                    "type": "realtime",
                    "model": configuration.model,
                    "instructions": configuration.instructions,
                    "output_modalities": ["audio"],
                    "audio": {
                        "input": {
                            "format": input_format,
                            "transcription": transcription,
                            "noise_reduction": {"type": "near_field"},
                            "turn_detection": null,
                        },
                        "output": {
                            "format": input_format,
                            "voice": configuration.voice,
                            "speed": configuration.response_speed,
                        },
                    },
                },
            }),
            RealtimeVoiceProtocolMode::Grok => {
                let mut grok_transcription = Map::new();
                grok_transcription.insert("model".into(), json!(configuration.transcription_model));
                if let Some(language) = &configuration.input_language {
                    grok_transcription.insert("language_hint".into(), json!(language));
                }
                json!({
                    "type": "session.update",
                    "session": {
                        "instructions": configuration.instructions,
                        "voice": configuration.voice,
                        "turn_detection": null,
                        "audio": {
                            "input": {"format": input_format, "transcription": grok_transcription},
                            "output": {"format": input_format, "speed": configuration.response_speed},
                        },
                    },
                })
            }
            RealtimeVoiceProtocolMode::OpenAiBeta | RealtimeVoiceProtocolMode::Compatible => json!({
                "type": "session.update",
                "session": {
                    "model": configuration.model,
                    "instructions": configuration.instructions,
                    "modalities": ["text", "audio"],
                    "voice": configuration.voice,
                    "input_audio_format": "pcm16",
                    "output_audio_format": "pcm16",
                    "input_audio_transcription": transcription,
                    "turn_detection": null,
                },
            }),
            RealtimeVoiceProtocolMode::Automatic => json!({}),
        }
    }
}

#[async_trait(?Send)]
impl RealtimeVoiceTransport for OpenAiCompatibleRealtimeVoiceTransport {
    async fn connect(&self) -> Result<(), RealtimeError> {
        if self.state.borrow().did_resume {
            return Ok(());
        }
        require_safe(&self.configuration.endpoint)?;
        let request = Self::request(&self.configuration, &self.api_key)?;
        self.state.borrow_mut().did_resume = true;
        let secure = request.uri().scheme_str() == Some("wss");
        let connect = async {
            let connector = match secure {
                true => Some(Connector::Rustls(
                    native_tls_config().await.map_err(tokio_tungstenite::tungstenite::Error::Io)?,
                )),
                false => None,
            };
            tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector).await
        };
        let socket = tokio::select! {
            result = connect => result.map_err(|error| self.handshake_error(error))?.0,
            () = self.closed.cancelled() => return Err(RealtimeError::Cancelled),
        };
        if self.closed.is_cancelled() {
            return Err(RealtimeError::Cancelled);
        }
        let (sink, stream) = socket.split();
        *self.sink.lock().await = Some(sink);
        *self.stream.lock().await = Some(stream);
        self.send(self.session_update_payload()).await
    }

    async fn send_audio(&self, data: &[u8]) -> Result<(), RealtimeError> {
        if data.is_empty() {
            return Ok(());
        }
        self.state.borrow_mut().input_has_audio = true;
        self.send(json!({"type": "input_audio_buffer.append", "audio": BASE64.encode(data)})).await
    }

    async fn finish_input(
        &self,
        tag: RealtimeVoicePacketTag,
        request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        {
            let mut state = self.state.borrow_mut();
            if !state.input_has_audio {
                return Err(RealtimeVoiceError::EmptyInput.into());
            }
            if request.tag != tag {
                return Err(RealtimeVoiceError::ResponseCorrelationUnavailable.into());
            }
            if !state.correlation.enqueue_commit(tag) {
                return Err(RealtimeVoiceError::InputCorrelationLimitReached.into());
            }
            state.input_has_audio = false;
        }
        if let Err(error) = self.send(json!({"type": "input_audio_buffer.commit"})).await {
            self.state.borrow_mut().correlation.remove_pending_commit(tag);
            return Err(error);
        }
        self.request_response(request).await
    }

    async fn commit_input(&self, tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        {
            let mut state = self.state.borrow_mut();
            if !state.input_has_audio {
                return Err(RealtimeVoiceError::EmptyInput.into());
            }
            if !state.correlation.enqueue_commit(tag) {
                return Err(RealtimeVoiceError::InputCorrelationLimitReached.into());
            }
            state.input_has_audio = false;
        }
        let result = self.send(json!({"type": "input_audio_buffer.commit"})).await;
        if result.is_err() {
            self.state.borrow_mut().correlation.remove_pending_commit(tag);
        }
        result
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        self.send(json!({"type": "response.cancel"})).await
    }

    async fn clear_input(&self) -> Result<(), RealtimeError> {
        self.state.borrow_mut().input_has_audio = false;
        self.send(json!({"type": "input_audio_buffer.clear"})).await
    }

    async fn send_text(&self, text: &str, request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        let normalized = text.trim();
        if normalized.is_empty() {
            return Ok(());
        }
        self.send(json!({
            "type": "conversation.item.create",
            "item": {
                "type": "message",
                "role": "user",
                "content": [{"type": "input_text", "text": normalized}],
            },
        }))
        .await?;
        self.request_response(request).await
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        let mut stream = self.stream.lock().await;
        let Some(stream) = stream.as_mut() else {
            return Err(RealtimeError::Transport(CLOSED_MESSAGE.into()));
        };
        let message = tokio::select! {
            message = stream.next() => message,
            () = self.closed.cancelled() => return Err(RealtimeError::Cancelled),
        };
        match message {
            Some(Ok(Message::Text(text))) => self.decode_event(text.as_bytes()),
            Some(Ok(Message::Binary(data))) => self.decode_event(&data),
            Some(Ok(Message::Close(_))) | None => Err(RealtimeError::Transport(CLOSED_MESSAGE.into())),
            Some(Ok(_)) => Ok(RealtimeVoiceTransportEvent::Ignored),
            Some(Err(error)) => Err(self.socket_error(error)),
        }
    }

    async fn close(&self) {
        self.closed.cancel();
        let sink = self.sink.lock().await.take();
        if let Some(mut sink) = sink {
            let _ = tokio::time::timeout(CLOSE_BUDGET, sink.close()).await;
        }
        self.stream.lock().await.take();
    }
}

fn response_identifier(response: Option<&Value>) -> Option<String> {
    response.and_then(|response| response.get("id")).and_then(Value::as_str).map(str::to_owned)
}

fn string_metadata(value: Option<&Value>) -> Option<BTreeMap<String, String>> {
    let metadata = value?.as_object()?;
    metadata.iter().map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned()))).collect()
}

fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> = map.into_iter().map(|(key, value)| (key, sorted(value))).collect();
            Value::Object(ordered.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

fn split_fragment(url: &str) -> (&str, &str) {
    match url.find('#') {
        Some(index) => url.split_at(index),
        None => (url, ""),
    }
}

fn has_query_item(url: &str, name: &str) -> bool {
    let (base, _) = split_fragment(url);
    base.split_once('?').is_some_and(|(_, query)| {
        query.split('&').any(|item| item.split('=').next() == Some(name))
    })
}

fn append_query_item(url: &str, name: &str, value: &str) -> String {
    let (base, fragment) = split_fragment(url);
    let separator = match base.split_once('?') {
        Some((_, "")) => "",
        Some(_) => "&",
        None => "?",
    };
    format!("{base}{separator}{name}={}{fragment}", encode_query_value(value))
}

fn encode_query_value(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b'?' | b':' | b'@' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn native_tls_config() -> std::io::Result<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let config = tokio::task::spawn_blocking(load_native_tls_config).await.map_err(std::io::Error::other)??;
    Ok(CONFIG.get_or_init(|| config).clone())
}

fn load_native_tls_config() -> std::io::Result<Arc<rustls::ClientConfig>> {
    let loaded = rustls_native_certs::load_native_certs();
    if loaded.certs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no native root CA certificates found (errors: {:?})", loaded.errors),
        ));
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(loaded.certs);
    Ok(Arc::new(rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth()))
}
