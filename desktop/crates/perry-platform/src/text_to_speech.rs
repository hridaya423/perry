//! Speech synthesis, in place of AVSpeechSynthesizer and the Kokoro helper.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::unbounded_channel;

use crate::child_process::{LaunchRequest, ProcessLauncher};
use crate::helper_link::HelperLink;
use crate::models::{ModelFile, ModelPin};
use crate::service::{Events, ServiceError, ServiceResult};

pub mod pronounce;

#[cfg(unix)]
mod espeak;
#[cfg(unix)]
pub use espeak::LinuxSystemTextToSpeech;
#[cfg(windows)]
mod winrt;
#[cfg(windows)]
pub use winrt::WindowsTextToSpeech;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub language: String,
    pub is_premium: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeechPcm {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

pub trait TextToSpeech: Send + Sync {
    fn voices(&self) -> Vec<Voice>;
    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>>;
    /// Gets ready for a sentence that is expected soon, without blocking.
    fn warm(&self) {}
}

const KOKORO_REVISION: &str =
    "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_0/resolve/f7b96bb6bef5c5da4d3aa4f4e0498fbbf62dc78b/";

static KOKORO_FILES: LazyLock<&'static [ModelFile]> = LazyLock::new(|| {
    let files: Vec<ModelFile> = include_str!("text_to_speech/kokoro_files.txt")
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, ' ');
            let (sha256, size, path) = (fields.next()?, fields.next()?.parse().ok()?, fields.next()?);
            let url: &'static str = Box::leak(format!("{KOKORO_REVISION}{path}").into_boxed_str());
            Some(ModelFile { path, url, size, sha256 })
        })
        .collect();
    Box::leak(files.into_boxed_slice())
});

/// Kokoro 82M v1.0 for sherpa-onnx, English files only (model, voices, US and UK lexicons),
/// Apache-2.0. sherpa-onnx 2 reads no espeak-ng data, so none is downloaded.
pub fn kokoro_pin() -> ModelPin {
    ModelPin { id: "kokoro-multi-lang-v1_0", name: "Perry's voice", license: "Apache-2.0", files: *KOKORO_FILES }
}

/// Kokoro v1.0's English speakers, by the speaker number sherpa-onnx gives each.
pub const KOKORO_SPEAKERS: [(&str, i32); 28] = [
    ("af_alloy", 0),
    ("af_aoede", 1),
    ("af_bella", 2),
    ("af_heart", 3),
    ("af_jessica", 4),
    ("af_kore", 5),
    ("af_nicole", 6),
    ("af_nova", 7),
    ("af_river", 8),
    ("af_sarah", 9),
    ("af_sky", 10),
    ("am_adam", 11),
    ("am_echo", 12),
    ("am_eric", 13),
    ("am_fenrir", 14),
    ("am_liam", 15),
    ("am_michael", 16),
    ("am_onyx", 17),
    ("am_puck", 18),
    ("am_santa", 19),
    ("bf_alice", 20),
    ("bf_emma", 21),
    ("bf_isabella", 22),
    ("bf_lily", 23),
    ("bm_daniel", 24),
    ("bm_fable", 25),
    ("bm_george", 26),
    ("bm_lewis", 27),
];

pub const VOICE_HELPER_NAME: &str = if cfg!(windows) { "perry-voice-helper.exe" } else { "perry-voice-helper" };

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One running `perry-voice-helper`, started through the process launcher, speaking the Kokoro
/// helper protocol (`App/Voice/KokoroVoice.swift`): a `{"ready":true}` line, then per request a
/// `{"text","voice","speed"}` line answered by a `{"bytes","rate"}` line and 16-bit PCM.
pub struct VoiceHelperLink {
    link: HelperLink,
    reader: BufReader<std::net::TcpStream>,
}

impl VoiceHelperLink {
    pub fn launch(launcher: &dyn ProcessLauncher, request: &LaunchRequest) -> std::io::Result<Self> {
        let link = HelperLink::launch(launcher, request, Duration::from_secs(10))?;
        let mut reader = BufReader::new(link.stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let ready: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            return Err(std::io::Error::other(format!("the voice helper did not start: {}", line.trim())));
        }
        Ok(Self { link, reader })
    }

    pub fn process_id(&self) -> u32 {
        self.link.process_id()
    }

    /// One request and its reply: PCM16 samples as floats and their rate.
    pub fn synthesize(&mut self, text: &str, voice: &str, speed: f32) -> ServiceResult<SpeechPcm> {
        let lost = |_| ServiceError::Failed("The local voice stopped unexpectedly.".into());
        let mut request = serde_json::to_vec(&serde_json::json!({"text": text, "voice": voice, "speed": speed}))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        request.push(b'\n');
        let mut writer = self.link.stream.try_clone().map_err(lost)?;
        writer.write_all(&request).and_then(|()| writer.flush()).map_err(lost)?;
        let mut line = String::new();
        if self.reader.read_line(&mut line).map_err(lost)? == 0 {
            return Err(ServiceError::Failed("The local voice stopped unexpectedly.".into()));
        }
        let header: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
        let bytes = header.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
        if let Some(error) = header.get("error").and_then(Value::as_str)
            && bytes == 0
        {
            return Err(ServiceError::Failed(format!("The local voice failed: {error}")));
        }
        let rate =
            header.get("rate").and_then(Value::as_u64).and_then(|rate| u32::try_from(rate).ok()).unwrap_or(24_000);
        let mut pcm = vec![0u8; bytes];
        self.reader.read_exact(&mut pcm).map_err(lost)?;
        let samples =
            pcm.as_chunks::<2>().0.iter().map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32_768.0).collect();
        Ok(SpeechPcm { samples, sample_rate: rate })
    }
}

/// [`TextToSpeech`] through `perry-voice-helper` and Kokoro. The helper starts on the first
/// request and exits [`HelperTextToSpeech::IDLE_EXIT`] after the last one.
pub struct HelperTextToSpeech {
    launcher: Arc<dyn ProcessLauncher>,
    request: LaunchRequest,
    models: PathBuf,
    link: Arc<Mutex<Option<VoiceHelperLink>>>,
    uses: Arc<Mutex<u64>>,
}

impl HelperTextToSpeech {
    pub const IDLE_EXIT: Duration = Duration::from_secs(60);

    /// `models` is the folder that holds [`kokoro_pin`]'s files.
    pub fn new(launcher: Arc<dyn ProcessLauncher>, executable: PathBuf, models: PathBuf) -> Self {
        let environment = crate::speech_to_text::helper::helper_environment(
            &crate::speech_to_text::helper::minimal_environment(),
            &executable,
        );
        let request = LaunchRequest {
            executable,
            arguments: vec!["--models".into(), models.to_string_lossy().into_owned()],
            working_directory: None,
            environment,
        };
        Self { launcher, request, models, link: Arc::default(), uses: Arc::default() }
    }

    pub fn is_installed(&self) -> bool {
        crate::models::is_installed_in(&kokoro_pin(), &self.models)
    }

    pub fn process_id(&self) -> Option<u32> {
        lock(&self.link).as_ref().map(VoiceHelperLink::process_id)
    }
}

impl TextToSpeech for HelperTextToSpeech {
    fn warm(&self) {
        if !self.is_installed() {
            return;
        }
        let (link, uses, launcher, request) =
            (self.link.clone(), self.uses.clone(), self.launcher.clone(), self.request.clone());
        let use_count = {
            let mut uses = lock(&uses);
            *uses += 1;
            *uses
        };
        let _ = std::thread::Builder::new().name("perry-voice-warm".into()).spawn(move || {
            {
                let mut guard = lock(&link);
                if guard.is_none() {
                    *guard = VoiceHelperLink::launch(launcher.as_ref(), &request).ok();
                }
            }
            std::thread::sleep(Self::IDLE_EXIT);
            if *lock(&uses) == use_count {
                lock(&link).take();
            }
        });
    }

    fn voices(&self) -> Vec<Voice> {
        if !self.is_installed() {
            return Vec::new();
        }
        KOKORO_SPEAKERS
            .iter()
            .map(|(id, _)| Voice {
                id: (*id).to_owned(),
                name: id.split_once('_').map_or(*id, |(_, name)| name).to_owned(),
                language: if id.starts_with('b') { "en-GB".into() } else { "en-US".into() },
                is_premium: true,
            })
            .collect()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        if !self.is_installed() {
            return Err(ServiceError::NotAvailable("The local voice is not installed.".into()));
        }
        let voice =
            voice.filter(|voice| KOKORO_SPEAKERS.iter().any(|(id, _)| id == voice)).unwrap_or("af_heart").to_owned();
        let (sender, receiver) = unbounded_channel();
        let (text, link, uses, launcher, request) =
            (text.to_owned(), self.link.clone(), self.uses.clone(), self.launcher.clone(), self.request.clone());
        let use_count = {
            let mut uses = lock(&uses);
            *uses += 1;
            *uses
        };
        std::thread::Builder::new()
            .name("perry-voice".into())
            .spawn(move || {
                let result = {
                    let mut guard = lock(&link);
                    if guard.is_none() {
                        match VoiceHelperLink::launch(launcher.as_ref(), &request) {
                            Ok(started) => *guard = Some(started),
                            Err(error) => {
                                let _ = sender.send(Err(ServiceError::NotAvailable(format!(
                                    "The local voice could not start: {error}"
                                ))));
                                return;
                            }
                        }
                    }
                    let helper = guard.as_mut().expect("started above");
                    let result = helper.synthesize(&text, &voice, rate.clamp(0.5, 2.0) as f32);
                    if result.is_err() {
                        guard.take();
                    }
                    result
                };
                let _ = sender.send(result);
                std::thread::sleep(Self::IDLE_EXIT);
                if *lock(&uses) == use_count {
                    lock(&link).take();
                }
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(receiver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kokoro_pin_lists_every_english_file_with_a_checksum() {
        let pin = kokoro_pin();
        for name in ["model.onnx", "voices.bin", "tokens.txt", "lexicon-us-en.txt", "lexicon-gb-en.txt", "LICENSE"] {
            assert!(pin.files.iter().any(|file| file.path == name), "{name} is missing");
        }
        assert!(pin.files.iter().all(|file| file.sha256.len() == 64 && file.size > 0 && file.url.ends_with(file.path)));
        assert!(pin.size() > 300_000_000);
    }

    #[test]
    fn perry_s_default_kokoro_voices_are_speakers_of_the_model() {
        for voice in ["af_heart", "af_bella", "am_michael", "bf_emma", "bm_george"] {
            assert!(KOKORO_SPEAKERS.iter().any(|(id, _)| *id == voice), "{voice}");
        }
    }
}
