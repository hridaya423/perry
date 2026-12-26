//! The local Kokoro voice (`App/Voice/KokoroVoice.swift`): the voice list, the
//! install marker, the installer, and the `perry-voice` helper's stdin JSON
//! and stdout PCM protocol.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_platform::FileSystem;
use perry_platform::child_process::{LaunchRequest, ProcessLauncher};
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::sync::mpsc::unbounded_channel;

use super::neural::{CloudVoiceOption, NeuralAudio, NeuralSpeechError, NeuralVoice};

pub const DEFAULT_VOICE: &str = "af_heart";
pub const VOICE_PREFERENCE_KEY: &str = "perry.speech.kokoroVoice";
/// The helper exits after this long without a request.
pub const IDLE_EXIT: Duration = Duration::from_secs(60);
/// `--legacy` and `.installed-ane` select the macOS 27 Core ML route, which
/// no other system has.
pub const MARKER: &str = ".installed";

pub fn voices() -> Vec<CloudVoiceOption> {
    vec![
        CloudVoiceOption::new("af_heart", "Heart", Some("Warm, American")),
        CloudVoiceOption::new("af_bella", "Bella", Some("Bright, American")),
        CloudVoiceOption::new("am_michael", "Michael", Some("Calm, American")),
        CloudVoiceOption::new("bf_emma", "Emma", Some("Clear, British")),
        CloudVoiceOption::new("bm_george", "George", Some("Low, British")),
    ]
}

/// `Perry/Voices/Kokoro` under the application support directory.
pub fn models_directory(application_support: &Path) -> PathBuf {
    application_support.join("Perry").join("Voices").join("Kokoro")
}

pub fn helper_arguments(models: &Path) -> Vec<String> {
    vec!["--models".into(), models.to_string_lossy().into_owned()]
}

pub fn is_installed(file_system: &dyn FileSystem, models: &Path) -> bool {
    file_system.exists(&models.join(MARKER))
}

/// `KokoroHelper.Request`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HelperRequest {
    pub text: String,
    pub voice: String,
    pub speed: f32,
}

fn stopped() -> NeuralSpeechError {
    NeuralSpeechError::new("The local voice stopped unexpectedly.")
}

/// Reads one newline-terminated JSON header. End of stream means the helper died.
pub fn read_header(reader: &mut dyn BufRead) -> Result<Map<String, Value>, NeuralSpeechError> {
    let mut line = Vec::new();
    match reader.read_until(b'\n', &mut line) {
        Ok(0) | Err(_) => return Err(stopped()),
        Ok(_) if line.last() != Some(&b'\n') => return Err(stopped()),
        Ok(_) => {}
    }
    line.pop();
    Ok(match serde_json::from_slice::<Value>(&line) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    })
}

/// One request and its PCM reply, as `KokoroHelper.run(_:)`.
pub fn exchange(
    input: &mut dyn Write,
    output: &mut dyn BufRead,
    request: &HelperRequest,
) -> Result<Vec<u8>, NeuralSpeechError> {
    let mut line = serde_json::to_vec(request).map_err(|error| NeuralSpeechError::new(error.to_string()))?;
    line.push(b'\n');
    input.write_all(&line).and_then(|()| input.flush()).map_err(|_| stopped())?;
    let header = read_header(output)?;
    let count = header.get("bytes").and_then(Value::as_u64).unwrap_or(0) as usize;
    if let Some(error) = header.get("error").and_then(Value::as_str)
        && count == 0
    {
        return Err(NeuralSpeechError::new(format!("The local voice failed: {error}")));
    }
    let mut pcm = vec![0; count];
    output.read_exact(&mut pcm).map_err(|_| stopped())?;
    Ok(pcm)
}

/// The helper's pipes: requests go to `input`, headers and PCM come from `output`.
pub struct HelperPipes {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn BufRead + Send>,
}

struct LinkedOutput(perry_platform::helper_link::HelperLink);

impl io::Read for LinkedOutput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        io::Read::read(&mut &self.0.stream, buffer)
    }
}

/// The spawn function for [`KokoroHelper::new`]: starts `perry-voice-helper --models <dir>`
/// through the platform launcher (process group on Linux, job object on Windows) and links its
/// protocol stream. Dropping the pipes ends the helper.
pub fn linked_spawn(
    launcher: Arc<dyn ProcessLauncher>,
    helper: PathBuf,
    models: PathBuf,
    environment: BTreeMap<String, String>,
) -> impl Fn() -> io::Result<HelperPipes> + Send + Sync + 'static {
    move || {
        let request = LaunchRequest {
            executable: helper.clone(),
            arguments: helper_arguments(&models),
            working_directory: None,
            environment: perry_platform::speech_to_text::helper::helper_environment(&environment, &helper),
        };
        let link = perry_platform::helper_link::HelperLink::launch(launcher.as_ref(), &request, Duration::from_secs(10))?;
        let input = link.stream.try_clone()?;
        Ok(HelperPipes { input: Box::new(input), output: Box::new(io::BufReader::new(LinkedOutput(link))) })
    }
}

type Spawn = Box<dyn Fn() -> io::Result<HelperPipes> + Send + Sync>;

/// `KokoroHelper`: one long-lived helper, started on the first request and
/// stopped after [`IDLE_EXIT`]. Once it dies mid-reply it counts as crashed and
/// Perry stops routing speech to it.
pub struct KokoroHelper {
    spawn: Spawn,
    pipes: Mutex<Option<HelperPipes>>,
    crashed: AtomicBool,
    last_use: Mutex<u64>,
}

impl KokoroHelper {
    pub fn new(spawn: impl Fn() -> io::Result<HelperPipes> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { spawn: Box::new(spawn), pipes: Mutex::new(None), crashed: AtomicBool::new(false), last_use: Mutex::new(0) })
    }

    pub fn crashed(&self) -> bool {
        self.crashed.load(Ordering::SeqCst)
    }

    pub fn is_running(&self) -> bool {
        self.pipes.lock().unwrap().is_some()
    }

    fn started<'a>(&self, pipes: &'a mut Option<HelperPipes>) -> Result<&'a mut HelperPipes, NeuralSpeechError> {
        if pipes.is_none() {
            let mut fresh = (self.spawn)().map_err(|_| NeuralSpeechError::new("The local voice helper is missing from this build."))?;
            let ready = read_header(fresh.output.as_mut()).inspect_err(|_| self.crashed.store(true, Ordering::SeqCst))?;
            if ready.get("ready").and_then(Value::as_bool) != Some(true) {
                return Err(NeuralSpeechError::new("The local voice could not start."));
            }
            *pipes = Some(fresh);
        }
        Ok(pipes.as_mut().expect("started above"))
    }

    /// Synthesizes on the calling thread.
    pub fn synthesize(&self, request: &HelperRequest) -> Result<Vec<u8>, NeuralSpeechError> {
        let mut guard = self.pipes.lock().unwrap();
        *self.last_use.lock().unwrap() += 1;
        let pipes = self.started(&mut guard)?;
        let result = exchange(pipes.input.as_mut(), pipes.output.as_mut(), request);
        if result.as_ref().is_err_and(|error| *error == stopped()) {
            self.crashed.store(true, Ordering::SeqCst);
            guard.take();
        }
        result
    }

    /// Starts the helper, which loads the model, without blocking the caller.
    pub fn warm(self: &Arc<Self>) {
        let helper = self.clone();
        let _ = std::thread::Builder::new().name("perry-voice-warm".into()).spawn(move || {
            let use_count = {
                let mut pipes = helper.pipes.lock().unwrap();
                let mut last_use = helper.last_use.lock().unwrap();
                *last_use += 1;
                let use_count = *last_use;
                drop(last_use);
                if helper.started(&mut pipes).is_err() {
                    return;
                }
                use_count
            };
            std::thread::sleep(IDLE_EXIT);
            helper.exit_if_idle(use_count);
        });
    }

    fn exit_if_idle(&self, use_count: u64) {
        if *self.last_use.lock().unwrap() == use_count {
            self.pipes.lock().unwrap().take();
        }
    }

    pub fn terminate(&self) {
        self.pipes.lock().unwrap().take();
    }
}

/// `KokoroVoice`.
#[derive(Clone)]
pub struct KokoroVoice {
    pub voice: String,
    pub speed: f64,
    pub helper: Arc<KokoroHelper>,
}

impl NeuralVoice for KokoroVoice {
    fn spells_numbers(&self) -> bool {
        false
    }

    fn warm(&self) {
        self.helper.warm();
    }

    fn audio(&self, text: &str, _previous: Option<&str>) -> NeuralAudio {
        let request = HelperRequest { text: text.into(), voice: self.voice.clone(), speed: self.speed as f32 };
        let helper = self.helper.clone();
        let (sender, receiver) = unbounded_channel();
        tokio::spawn(async move {
            let worker = helper.clone();
            let result = tokio::task::spawn_blocking(move || {
                let result = worker.synthesize(&request);
                (result, *worker.last_use.lock().unwrap())
            })
            .await;
            match result {
                Ok((result, use_count)) => {
                    let _ = sender.send(result);
                    drop(sender);
                    tokio::time::sleep(IDLE_EXIT).await;
                    helper.exit_if_idle(use_count);
                }
                Err(_) => {
                    let _ = sender.send(Err(stopped()));
                }
            }
        });
        receiver
    }
}

/// `KokoroInstaller`'s published state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallerState {
    pub downloading: bool,
    pub failure: Option<String>,
}

/// Runs `perry-voice-helper --install --models <dir>` through the platform
/// launcher, so the download stops with Perry, then writes the marker.
pub async fn install(
    launcher: Arc<dyn ProcessLauncher>,
    file_system: Arc<dyn FileSystem>,
    helper: PathBuf,
    models: PathBuf,
    environment: BTreeMap<String, String>,
) -> Result<(), NeuralSpeechError> {
    file_system.create_dir_all(&models).map_err(|error| NeuralSpeechError::new(error.to_string()))?;
    let mut arguments = vec!["--install".to_owned()];
    arguments.extend(helper_arguments(&models));
    let environment = perry_platform::speech_to_text::helper::helper_environment(&environment, &helper);
    let request = LaunchRequest { executable: helper, arguments, working_directory: None, environment };
    let status = tokio::task::spawn_blocking(move || {
        let child = launcher
            .launch(&request)
            .map_err(|_| NeuralSpeechError::new("The local voice helper is missing from this build."))?;
        child.wait().map_err(|error| NeuralSpeechError::new(error.to_string()))
    })
    .await
    .map_err(|error| NeuralSpeechError::new(error.to_string()))??;
    if status != 0 {
        return Err(NeuralSpeechError::new(
            "The local voice did not finish installing. Check the network and try again.",
        ));
    }
    file_system.write_atomic(&models.join(MARKER), &[]).map_err(|error| NeuralSpeechError::new(error.to_string()))
}
