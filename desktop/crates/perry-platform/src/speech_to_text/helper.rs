//! Recognition in the `perry-speech` helper process, so a model crash cannot take Perry down.
//!
//! The helper starts on the first stream, off the caller's thread, and exits [`SpeechHelper::idle_exit`] after the last
//! one ends, so an idle Perry runs no recognizer. Audio goes over a [`HelperLink`] as frames;
//! results come back as JSON events tagged with their stream.

use std::collections::HashMap;
use std::io::BufReader;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::{Recognition, RecognizedWord, SpeechToText};
use crate::audio_input::AudioFrames;
use crate::child_process::{LaunchRequest, ProcessLauncher};
use crate::helper_link::{HelperLink, read_frame, write_frame};
use crate::keyword_spotter::{KeywordHit, KeywordSpotter};
use crate::models::{self, ModelPin};
use crate::service::{Events, ServiceError, ServiceResult};

pub const START: u8 = 1;
pub const AUDIO: u8 = 2;
pub const END: u8 = 3;
pub const CANCEL: u8 = 4;
pub const EVENT: u8 = 10;

/// The model the helper loads.
pub const PIN: ModelPin = models::STREAMING_ENGLISH;
pub const HELPER_NAME: &str = if cfg!(windows) { "perry-speech.exe" } else { "perry-speech" };

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartRequest {
    pub stream: u32,
    /// Words to bias recognition toward.
    pub hotwords: Vec<String>,
    /// Set for keyword spotting: report a hit each time this phrase is heard.
    pub phrase: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperEvent {
    Partial {
        stream: u32,
        text: String,
        #[serde(default)]
        words: Vec<HelperWord>,
    },
    Final {
        stream: u32,
        text: String,
        words: Vec<HelperWord>,
    },
    Hit {
        stream: u32,
        phrase: String,
        timestamp: f64,
    },
    Failed {
        stream: u32,
        message: String,
    },
    Done {
        stream: u32,
    },
}

impl HelperEvent {
    pub fn stream(&self) -> u32 {
        match self {
            Self::Partial { stream, .. }
            | Self::Final { stream, .. }
            | Self::Hit { stream, .. }
            | Self::Failed { stream, .. }
            | Self::Done { stream } => *stream,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelperWord {
    pub text: String,
    pub start: f64,
    pub duration: f64,
}

/// An audio frame: stream id, sample rate, then mono `f32` samples, all little-endian.
pub fn encode_audio(stream: u32, sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(8 + samples.len() * 4);
    payload.extend_from_slice(&stream.to_le_bytes());
    payload.extend_from_slice(&sample_rate.to_le_bytes());
    for sample in samples {
        payload.extend_from_slice(&sample.to_le_bytes());
    }
    payload
}

pub fn decode_audio(payload: &[u8]) -> Option<(u32, u32, Vec<f32>)> {
    let stream = u32::from_le_bytes(payload.get(0..4)?.try_into().ok()?);
    let rate = u32::from_le_bytes(payload.get(4..8)?.try_into().ok()?);
    let samples = payload[8..].as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
    Some((stream, rate, samples))
}

/// Interleaved frames mixed down to mono, as the recognizer takes.
pub fn mono(frames: &AudioFrames) -> Vec<f32> {
    let channels = usize::from(frames.format.channels.max(1));
    if channels == 1 {
        return frames.samples.clone();
    }
    frames.samples.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect()
}

fn recognized(text: &str, words: Vec<HelperWord>) -> Vec<RecognizedWord> {
    let shown: Vec<&str> = text.split_whitespace().collect();
    words
        .into_iter()
        .enumerate()
        .map(|(index, word)| RecognizedWord {
            text: shown.get(index).map_or(word.text, |text| (*text).to_owned()),
            start: word.start,
            duration: word.duration,
        })
        .collect()
}

/// The recognizer writes upper-case words without punctuation. This lower-cases them,
/// capitalizes the first word and "I", and gives a custom word its own spelling.
pub fn presentable(text: &str, custom_words: &[String]) -> String {
    let mut spelled: HashMap<String, &str> = HashMap::new();
    for custom in custom_words {
        for word in custom.split_whitespace() {
            spelled.insert(word.to_lowercase(), word);
        }
    }
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let lower = word.to_lowercase();
        let shown = if let Some(custom) = spelled.get(&lower) {
            (*custom).to_owned()
        } else if lower == "i" || lower.starts_with("i'") {
            let mut chars = lower.chars();
            chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
        } else {
            lower
        };
        words.push(shown);
    }
    if let Some(first) = words.first_mut() {
        let mut chars = first.chars();
        if let Some(initial) = chars.next() {
            *first = initial.to_uppercase().chain(chars).collect();
        }
    }
    words.join(" ")
}

/// Hotwords in the form sherpa-onnx takes: one phrase per line, upper case for this model.
pub fn hotword_lines(words: &[String]) -> String {
    words
        .iter()
        .map(|word| word.split_whitespace().map(str::to_uppercase).collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

type Route = Box<dyn FnMut(HelperEvent) -> bool + Send>;

struct Connection {
    link: HelperLink,
    writer: Arc<Mutex<TcpStream>>,
    routes: Arc<Mutex<HashMap<u32, Route>>>,
}

#[derive(Default)]
struct State {
    connection: Option<Connection>,
    next_stream: u32,
    active: usize,
    uses: u64,
}

/// The shared client for one `perry-speech` process, used by both [`HelperSpeechToText`] and
/// [`HelperKeywordSpotter`](crate::keyword_spotter::HelperKeywordSpotter).
pub struct SpeechHelper {
    launcher: Arc<dyn ProcessLauncher>,
    executable: PathBuf,
    models: PathBuf,
    environment: std::collections::BTreeMap<String, String>,
    idle_exit_ms: std::sync::atomic::AtomicU64,
    state: Mutex<State>,
    me: Weak<SpeechHelper>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn not_installed() -> ServiceError {
    ServiceError::NotAvailable("The speech recognition model is not installed.".into())
}

const STOPPED: &str = "The speech recognizer stopped unexpectedly.";

impl SpeechHelper {
    /// `executable` is the `perry-speech` binary; `models` is the root that holds [`PIN`].
    pub fn new(
        launcher: Arc<dyn ProcessLauncher>,
        executable: PathBuf,
        models: PathBuf,
        environment: std::collections::BTreeMap<String, String>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            launcher,
            executable,
            models,
            environment,
            idle_exit_ms: std::sync::atomic::AtomicU64::new(30_000),
            state: Mutex::default(),
            me: me.clone(),
        })
    }

    /// The helper next to the running executable, models under [`models::models_root`].
    pub fn beside_executable(launcher: Arc<dyn ProcessLauncher>) -> Option<Arc<Self>> {
        let executable = crate::host_directory().join(HELPER_NAME);
        let environment = minimal_environment();
        Some(Self::new(launcher, executable, models::models_root()?, environment))
    }

    /// How long the helper stays up after its last stream ends. 30 s by default.
    pub fn idle_exit(&self) -> Duration {
        Duration::from_millis(self.idle_exit_ms.load(std::sync::atomic::Ordering::Relaxed))
    }

    pub fn set_idle_exit(&self, idle_exit: Duration) {
        let millis = u64::try_from(idle_exit.as_millis()).unwrap_or(u64::MAX);
        self.idle_exit_ms.store(millis, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_installed(&self) -> bool {
        models::is_installed(&PIN, &self.models)
    }

    /// The helper's process ID while it runs.
    pub fn process_id(&self) -> Option<u32> {
        lock(&self.state)
            .connection
            .as_ref()
            .filter(|connection| connection.link.is_running())
            .map(|connection| connection.link.process_id())
    }

    fn connect(&self, state: &mut State) -> ServiceResult<()> {
        if state.connection.as_ref().is_some_and(|connection| connection.link.is_running()) {
            return Ok(());
        }
        state.connection = None;
        let request = LaunchRequest {
            executable: self.executable.clone(),
            arguments: vec!["--models".into(), PIN.directory(&self.models).to_string_lossy().into_owned()],
            working_directory: None,
            environment: helper_environment(&self.environment, &self.executable),
        };
        let link = HelperLink::launch(self.launcher.as_ref(), &request, Duration::from_secs(10))
            .map_err(|error| ServiceError::NotAvailable(format!("The speech recognizer could not start: {error}")))?;
        let reader = link.stream.try_clone().map_err(|error| ServiceError::Failed(error.to_string()))?;
        let writer =
            Arc::new(Mutex::new(link.stream.try_clone().map_err(|error| ServiceError::Failed(error.to_string()))?));
        let routes: Arc<Mutex<HashMap<u32, Route>>> = Arc::default();
        let reading = routes.clone();
        let owner = self.me.clone();
        let process = link.process_id();
        std::thread::Builder::new()
            .name("perry-speech-reader".into())
            .spawn(move || read_events(reader, reading, owner, process))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        state.connection = Some(Connection { link, writer, routes });
        Ok(())
    }

    fn open(&self, request: &StartRequest, route: Route) -> ServiceResult<(u32, Arc<Mutex<TcpStream>>)> {
        if !self.is_installed() {
            return Err(not_installed());
        }
        let mut state = lock(&self.state);
        self.connect(&mut state)?;
        state.next_stream = state.next_stream.wrapping_add(1);
        let stream = state.next_stream;
        state.active += 1;
        state.uses += 1;
        let (routes, writer) = state
            .connection
            .as_ref()
            .map(|connection| (connection.routes.clone(), connection.writer.clone()))
            .expect("connected above");
        lock(&routes).insert(stream, route);
        let request = StartRequest { stream, ..request.clone() };
        let payload = serde_json::to_vec(&request).map_err(|error| ServiceError::Failed(error.to_string()))?;
        if let Err(error) = write_frame(&mut *lock(&writer), START, &payload) {
            lock(&routes).remove(&stream);
            state.active -= 1;
            state.connection = None;
            return Err(ServiceError::Failed(error.to_string()));
        }
        Ok((stream, writer))
    }

    fn finished(&self) {
        let uses = {
            let mut state = lock(&self.state);
            state.active = state.active.saturating_sub(1);
            if state.active > 0 {
                return;
            }
            state.uses
        };
        let owner = self.me.clone();
        let idle = self.idle_exit();
        let _ = std::thread::Builder::new().name("perry-speech-idle".into()).spawn(move || {
            std::thread::sleep(idle);
            let Some(helper) = owner.upgrade() else { return };
            let mut state = lock(&helper.state);
            if state.active == 0 && state.uses == uses {
                state.connection = None;
            }
        });
    }

    fn lost(&self, process: u32) {
        let mut state = lock(&self.state);
        if state.connection.as_ref().is_some_and(|connection| connection.link.process_id() == process) {
            state.connection = None;
        }
    }

    /// Ends the helper now.
    pub fn terminate(&self) {
        lock(&self.state).connection = None;
    }

    fn feed(
        stream: u32,
        writer: Arc<Mutex<TcpStream>>,
        mut audio: Events<AudioFrames>,
        results_closed: impl Fn() -> bool + Send + 'static,
    ) {
        let _ = std::thread::Builder::new().name("perry-speech-feed".into()).spawn(move || {
            let mut ending = END;
            while let Some(frames) = audio.blocking_recv() {
                if results_closed() {
                    ending = CANCEL;
                    break;
                }
                let payload = encode_audio(stream, frames.format.sample_rate, &mono(&frames));
                if write_frame(&mut *lock(&writer), AUDIO, &payload).is_err() {
                    return;
                }
            }
            let _ = write_frame(&mut *lock(&writer), ending, &stream.to_le_bytes());
        });
    }
}

fn read_events(stream: TcpStream, routes: Arc<Mutex<HashMap<u32, Route>>>, owner: Weak<SpeechHelper>, process: u32) {
    let mut reader = BufReader::new(stream);
    while let Ok(Some((kind, payload))) = read_frame(&mut reader) {
        if kind != EVENT {
            continue;
        }
        let Ok(event) = serde_json::from_slice::<HelperEvent>(&payload) else { continue };
        let id = event.stream();
        let ended = matches!(event, HelperEvent::Done { .. } | HelperEvent::Failed { .. });
        let keep = {
            let mut routes = lock(&routes);
            match routes.get_mut(&id) {
                Some(route) => {
                    let keep = route(event) && !ended;
                    if !keep {
                        routes.remove(&id);
                    }
                    keep
                }
                None => true,
            }
        };
        if !keep && let Some(helper) = owner.upgrade() {
            helper.finished();
        }
    }
    let orphaned: Vec<(u32, Route)> = lock(&routes).drain().collect();
    let helper = owner.upgrade();
    if let Some(helper) = &helper {
        helper.lost(process);
    }
    for (stream, mut route) in orphaned {
        route(HelperEvent::Failed { stream, message: STOPPED.into() });
        if let Some(helper) = &helper {
            helper.finished();
        }
    }
}

/// The helper's environment. On Linux the sherpa-onnx and ONNX Runtime libraries sit next to
/// the helper, which has no `$ORIGIN` run path, so its folder leads `LD_LIBRARY_PATH`.
pub fn helper_environment(
    environment: &std::collections::BTreeMap<String, String>,
    executable: &std::path::Path,
) -> std::collections::BTreeMap<String, String> {
    let mut environment = environment.clone();
    if cfg!(target_os = "linux")
        && let Some(folder) = executable.parent()
    {
        let folder = folder.to_string_lossy().into_owned();
        let path = match environment.get("LD_LIBRARY_PATH").filter(|path| !path.is_empty()) {
            Some(existing) => format!("{folder}:{existing}"),
            None => folder,
        };
        environment.insert("LD_LIBRARY_PATH".into(), path);
    }
    environment
}

/// What a helper needs from Perry's environment: the system paths and nothing secret.
pub fn minimal_environment() -> std::collections::BTreeMap<String, String> {
    ["PATH", "SYSTEMROOT", "SystemRoot", "WINDIR", "TEMP", "TMP", "TMPDIR", "HOME", "LANG", "LD_LIBRARY_PATH"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name.to_owned(), value)))
        .collect()
}

/// [`SpeechToText`] through `perry-speech`. English only: the bundled model is English.
pub struct HelperSpeechToText {
    pub helper: Arc<SpeechHelper>,
}

fn english(language: Option<&str>) -> bool {
    language.is_none_or(|tag| tag.split(['-', '_']).next().is_some_and(|code| code.eq_ignore_ascii_case("en")))
}

impl SpeechToText for HelperSpeechToText {
    fn supports_on_device(&self) -> bool {
        self.helper.is_installed()
    }

    fn supported_languages(&self) -> Vec<String> {
        vec!["en-US".to_owned()]
    }

    fn stream(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        self.stream_with_context(audio, language, &[])
    }

    fn stream_with_context(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
        context: &[String],
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        if !english(language) {
            return Err(ServiceError::NotAvailable(format!(
                "On-device speech recognition supports English only, not {}.",
                language.unwrap_or_default()
            )));
        }
        let (sender, receiver) = unbounded_channel();
        let custom: Vec<String> = context.to_vec();
        let route_sender: UnboundedSender<ServiceResult<Recognition>> = sender.clone();
        let route: Route = Box::new(move |event| {
            let result = match event {
                HelperEvent::Partial { text, words, .. } => {
                    let text = presentable(&text, &custom);
                    let words = recognized(&text, words);
                    Ok(Recognition::Partial { text, words })
                }
                HelperEvent::Final { text, words, .. } => {
                    let text = presentable(&text, &custom);
                    let words = recognized(&text, words);
                    Ok(Recognition::Final { text, words })
                }
                HelperEvent::Failed { message, .. } => Err(ServiceError::Failed(message)),
                HelperEvent::Hit { .. } | HelperEvent::Done { .. } => return true,
            };
            route_sender.send(result).is_ok()
        });
        if !self.helper.is_installed() {
            return Err(not_installed());
        }
        let request = StartRequest { stream: 0, hotwords: context.to_vec(), phrase: None };
        let helper = self.helper.clone();
        // The caller opens the microphone next, so the launch must not hold it up. `audio` keeps
        // everything said meanwhile.
        std::thread::Builder::new()
            .name("perry-speech-open".into())
            .spawn(move || match helper.open(&request, route) {
                Ok((stream, writer)) => SpeechHelper::feed(stream, writer, audio, move || sender.is_closed()),
                Err(error) => {
                    let _ = sender.send(Err(error));
                }
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(receiver)
    }
}

/// [`KeywordSpotter`] through `perry-speech`: the same recognizer, biased toward the phrase,
/// reports a hit each time its words are heard in order.
pub struct HelperKeywordSpotter {
    pub helper: Arc<SpeechHelper>,
}

impl KeywordSpotter for HelperKeywordSpotter {
    fn listen(&self, phrase: &str, audio: Events<AudioFrames>) -> ServiceResult<Events<KeywordHit>> {
        let (sender, receiver) = unbounded_channel();
        let route_sender = sender.clone();
        let route: Route = Box::new(move |event| match event {
            HelperEvent::Hit { phrase, timestamp, .. } => route_sender.send(KeywordHit { phrase, timestamp }).is_ok(),
            _ => !route_sender.is_closed(),
        });
        let request = StartRequest { stream: 0, hotwords: vec![phrase.to_owned()], phrase: Some(phrase.to_owned()) };
        let (stream, writer) = self.helper.open(&request, route)?;
        SpeechHelper::feed(stream, writer, audio, move || sender.is_closed());
        Ok(receiver)
    }
}

/// Words of `text` that spell `phrase` in order, as normalized upper-case words.
pub fn phrase_heard(text: &str, phrase: &str) -> bool {
    let normalize = |value: &str| -> Vec<String> {
        value
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|word| !word.is_empty())
            .map(str::to_uppercase)
            .collect()
    };
    let (heard, wanted) = (normalize(text), normalize(phrase));
    !wanted.is_empty() && heard.windows(wanted.len()).any(|window| window == wanted.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizer_text_is_shown_in_sentence_case_with_custom_spellings() {
        let custom = vec!["Perry".to_owned(), "GitHub".to_owned()];
        assert_eq!(presentable("HEY PERRY I'M ON GITHUB", &custom), "Hey Perry I'm on GitHub");
        assert_eq!(presentable("", &custom), "");
    }

    #[test]
    fn hotwords_are_upper_case_phrases_separated_by_slashes() {
        assert_eq!(hotword_lines(&["Perry".into(), "open  GitHub".into(), " ".into()]), "PERRY/OPEN GITHUB");
    }

    #[test]
    fn a_phrase_is_heard_only_as_whole_words_in_order() {
        assert!(phrase_heard("OK SO HEY PERRY WHAT", "hey Perry"));
        assert!(!phrase_heard("PERRY HEY", "hey perry"));
        assert!(!phrase_heard("HEYPERRY", "hey perry"));
        assert!(!phrase_heard("HEY PERRY", ""));
    }

    #[test]
    fn audio_frames_round_trip_and_are_mixed_to_mono() {
        let payload = encode_audio(7, 48_000, &[0.5, -0.25]);
        assert_eq!(decode_audio(&payload), Some((7, 48_000, vec![0.5, -0.25])));
        let stereo = AudioFrames {
            samples: vec![1.0, 0.0, 0.5, 0.5],
            format: crate::audio_input::AudioFormat { sample_rate: 16_000, channels: 2 },
            timestamp: 0.0,
        };
        assert_eq!(mono(&stereo), vec![0.5, 0.5]);
    }

    #[test]
    fn only_english_or_an_unset_language_reaches_the_english_model() {
        assert!(english(None));
        assert!(english(Some("en-GB")));
        assert!(english(Some("en_US")));
        assert!(!english(Some("fr-FR")));
    }
}
