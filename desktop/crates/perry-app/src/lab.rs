use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use perry_contract::bridge::StateUpdate;
use perry_contract::event::ShellEvent;
use perry_platform::audio_input::{AudioCapture, AudioDevice, AudioFormat, AudioFrames, AudioInput, AudioRouteEvent, Conformer};
use perry_platform::audio_output::{AudioOutput, AudioRoute, PlaybackHandle};
use perry_platform::text_to_speech::{SpeechPcm, TextToSpeech, Voice};
use perry_platform::notifier::{Notification, NotificationResponse, Notifier};
use perry_platform::service::{Events, ServiceError, ServiceResult};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::host::Host;

fn configured(name: &str) -> Option<PathBuf> {
    cfg!(debug_assertions).then(|| std::env::var_os(name)).flatten().filter(|value| !value.is_empty()).map(PathBuf::from)
}

/// `PERRY_LAB_CALENDAR`: the one calendar, by display name, that Perry reads, debug builds only.
#[cfg(windows)]
pub fn lab_calendar() -> Option<String> {
    configured("PERRY_LAB_CALENDAR").map(|name| name.to_string_lossy().into_owned())
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// `PERRY_LAB_STATE_LOG`: every published slice as a JSON line `{"t", "update"}`, debug builds only.
pub struct StateLog(Mutex<File>);

impl StateLog {
    pub fn open() -> Option<Self> {
        let path = configured("PERRY_LAB_STATE_LOG")?;
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => Some(Self(Mutex::new(file))),
            Err(error) => {
                eprintln!("perry: {}: {error}", path.display());
                None
            }
        }
    }

    pub fn write(&self, update: &StateUpdate) {
        let line = serde_json::json!({ "t": now(), "update": update });
        let mut file = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let _ = writeln!(file, "{line}");
    }
}

/// `PERRY_LAB_CONTROL`: posts each `ShellEvent` JSON line appended to the file, debug builds only.
pub fn follow_control(host: Host) {
    let Some(path) = configured("PERRY_LAB_CONTROL") else { return };
    let spawned = std::thread::Builder::new().name("perry-lab-control".into()).spawn(move || {
        let _ = OpenOptions::new().create(true).append(true).open(&path);
        let mut offset = 0;
        loop {
            if let Ok(mut file) = File::open(&path)
                && file.seek(SeekFrom::Start(offset)).is_ok()
            {
                let mut reader = BufReader::new(file);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 0) {
                    if !line.ends_with('\n') {
                        break;
                    }
                    offset += line.len() as u64;
                    match serde_json::from_str::<ShellEvent>(line.trim()) {
                        Ok(event) => {
                            let _ = host.post(event);
                        }
                        Err(error) => eprintln!("perry: lab control: {error}: {}", line.trim()),
                    }
                    line.clear();
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    if let Err(error) = spawned {
        eprintln!("perry: the lab control thread did not start: {error}");
    }
}

/// `PERRY_LAB_AUDIO`: a microphone that plays a 16-bit PCM WAV file in real time through
/// `Conformer`, as a device's buffers would arrive, then silence. The file is read again at each
/// capture start, and again as soon as the file is replaced during a capture, so a drill can say a
/// different phrase each time. Debug builds only.
pub struct FedAudioInput {
    path: std::path::PathBuf,
    routes: Mutex<Vec<UnboundedSender<AudioRouteEvent>>>,
}

impl FedAudioInput {
    pub fn configured() -> Option<Self> {
        let path = configured("PERRY_LAB_AUDIO")?;
        match Self::read(&path) {
            Ok(_) => Some(Self { path, routes: Mutex::default() }),
            Err(error) => {
                eprintln!("perry: {}: {error}", path.display());
                None
            }
        }
    }

    fn read(path: &std::path::Path) -> Result<(Vec<f32>, AudioFormat), String> {
        std::fs::read(path).map_err(|error| error.to_string()).and_then(|bytes| wav(&bytes))
    }
}

fn wav(bytes: &[u8]) -> Result<(Vec<f32>, AudioFormat), String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let mut at = 12;
    let mut format = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
        let body = bytes.get(at + 8..at + 8 + size).ok_or("a WAV chunk runs past the end")?;
        match id {
            b"fmt " if body.len() >= 16 => {
                let tag = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if tag != 1 || bits != 16 || channels == 0 {
                    return Err("only 16-bit PCM WAV is supported".into());
                }
                format = Some(AudioFormat { sample_rate: rate, channels });
            }
            b"data" => {
                let format = format.ok_or("the WAV data comes before its format")?;
                let samples = body.as_chunks::<2>().0.iter().map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0).collect();
                return Ok((samples, format));
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    Err("the WAV file has no data".into())
}

struct FedCapture {
    frames: Events<AudioFrames>,
    stopped: Arc<AtomicBool>,
}

impl AudioCapture for FedCapture {
    fn frames(&mut self) -> &mut Events<AudioFrames> {
        &mut self.frames
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.frames.close();
    }
}

impl AudioInput for FedAudioInput {
    fn devices(&self) -> Vec<AudioDevice> {
        self.default_device().into_iter().collect()
    }

    fn default_device(&self) -> Option<AudioDevice> {
        Some(AudioDevice { id: "perry-lab".into(), name: "Lab samples".into(), is_bluetooth: false })
    }

    fn start(&self, _device: Option<&AudioDevice>, format: AudioFormat) -> ServiceResult<Box<dyn AudioCapture>> {
        let (sender, frames) = unbounded_channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let path = self.path.clone();
        let modified = move || std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        let mut stamp = modified();
        let (mut samples, mut input) = Self::read(&self.path).map_err(ServiceError::Failed)?;
        let path = self.path.clone();
        let stop = stopped.clone();
        std::thread::Builder::new()
            .name("perry-lab-audio".into())
            .spawn(move || {
                let mut conformer = Conformer::new(input, format);
                let mut at = 0;
                let mut tick = 0u32;
                while !stop.load(Ordering::SeqCst) {
                    let chunk = (input.sample_rate as usize / 50) * usize::from(input.channels);
                    let end = (at + chunk).min(samples.len());
                    let buffer = if at < end { samples[at..end].to_vec() } else { vec![0.0; chunk] };
                    at = end;
                    if sender.send(conformer.push(&buffer)).is_err() {
                        return;
                    }
                    tick = tick.wrapping_add(1);
                    if tick.is_multiple_of(10) {
                        let now = modified();
                        if now != stamp {
                            stamp = now;
                            if let Ok((next, format_of_next)) = Self::read(&path) {
                                samples = next;
                                input = format_of_next;
                                conformer = Conformer::new(input, format);
                                at = 0;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(Box::new(FedCapture { frames, stopped }))
    }

    fn route_events(&self) -> Events<AudioRouteEvent> {
        let (sender, events) = unbounded_channel();
        self.routes.lock().unwrap_or_else(|poison| poison.into_inner()).push(sender);
        events
    }
}

/// `PERRY_LAB_SPEAKER`: a speaker that plays nothing aloud. Each sound Perry plays is written to
/// that folder as a WAV file and a line in `speaker.jsonl`, and reports itself playing for the
/// sound's length, as a real device would. A file named `muted` in the folder makes it report a
/// muted output. Debug builds only.
pub struct LabSpeaker {
    folder: PathBuf,
    stopped: Arc<Mutex<f64>>,
}

static SOUNDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

impl LabSpeaker {
    pub fn configured() -> Option<Self> {
        let folder = configured("PERRY_LAB_SPEAKER")?;
        std::fs::create_dir_all(&folder).ok()?;
        Some(Self { folder, stopped: Arc::default() })
    }

    fn log(&self, row: serde_json::Value) {
        if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(self.folder.join("speaker.jsonl")) {
            let _ = writeln!(out, "{row}");
        }
    }
}

impl LabSpeaker {
    /// The voice Perry speaks with, with each sentence it is asked to say added to `speaker.jsonl`.
    pub fn voiced(voice: Arc<dyn TextToSpeech>) -> Arc<dyn TextToSpeech> {
        match configured("PERRY_LAB_SPEAKER") {
            Some(folder) => Arc::new(LoggedVoice { voice, folder }),
            None => voice,
        }
    }
}

struct LoggedVoice {
    voice: Arc<dyn TextToSpeech>,
    folder: PathBuf,
}

impl TextToSpeech for LoggedVoice {
    fn voices(&self) -> Vec<Voice> {
        self.voice.voices()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(self.folder.join("speaker.jsonl")) {
            let _ = writeln!(out, "{}", serde_json::json!({"t": now(), "kind": "say", "text": text, "voice": voice}));
        }
        self.voice.speak(text, voice, rate)
    }
}

struct LabPlayback {
    started: f64,
    ends: f64,
    stopped: Arc<Mutex<f64>>,
    log: PathBuf,
    file: PathBuf,
}

impl PlaybackHandle for LabPlayback {
    fn is_playing(&self) -> bool {
        let stopped = *self.stopped.lock().unwrap_or_else(|poison| poison.into_inner());
        now() < self.ends && stopped < self.started
    }

    fn stop(&mut self) {
        if now() < self.ends
            && let Ok(mut out) = OpenOptions::new().create(true).append(true).open(&self.log)
        {
            let _ = writeln!(out, "{}", serde_json::json!({"t": now(), "kind": "stop", "file": self.file}));
        }
        self.ends = self.ends.min(now());
    }
}

impl AudioOutput for LabSpeaker {
    fn play(&self, samples: Vec<f32>, sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>> {
        let number = SOUNDS.fetch_add(1, Ordering::SeqCst) + 1;
        let seconds = samples.len() as f64 / f64::from(sample_rate.max(1));
        let loudest = samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        let file = self.folder.join(format!("{number:03}.wav"));
        let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
        let data = (samples.len() * 2) as u32;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data.to_le_bytes());
        for sample in &samples {
            bytes.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(&file, bytes).map_err(|error| ServiceError::Failed(error.to_string()))?;
        let started = now();
        self.log(serde_json::json!({"t": started, "kind": "play", "file": file, "seconds": seconds, "peak": loudest}));
        Ok(Box::new(LabPlayback { started, ends: started + seconds, stopped: self.stopped.clone(), log: self.folder.join("speaker.jsonl"), file }))
    }

    fn play_cue(&self, file: &std::path::Path) -> ServiceResult<()> {
        self.log(serde_json::json!({"t": now(), "kind": "cue", "file": file}));
        Ok(())
    }

    fn route(&self) -> AudioRoute {
        AudioRoute { muted: self.folder.join("muted").exists(), ..AudioRoute::default() }
    }

    fn stop_all(&self) {
        *self.stopped.lock().unwrap_or_else(|poison| poison.into_inner()) = now();
        self.log(serde_json::json!({"t": now(), "kind": "stop_all"}));
    }
}

/// `PERRY_LAB_NOTIFICATIONS`: notifications that never reach the desktop. Each one is a line in
/// `notifications.jsonl` in that folder, and a line `<id> <action id>` appended to `respond` there
/// presses that button (`<id> -` clicks the notification itself). Debug builds only.
pub struct LabNotifier {
    folder: PathBuf,
    subscribers: Arc<Mutex<Vec<UnboundedSender<NotificationResponse>>>>,
}

impl LabNotifier {
    pub fn configured() -> Option<Self> {
        let folder = configured("PERRY_LAB_NOTIFICATIONS")?;
        std::fs::create_dir_all(&folder).ok()?;
        let subscribers: Arc<Mutex<Vec<UnboundedSender<NotificationResponse>>>> = Arc::default();
        let (watched, listeners) = (folder.join("respond"), subscribers.clone());
        std::thread::Builder::new()
            .name("perry-lab-notifications".into())
            .spawn(move || {
                let mut read = 0;
                loop {
                    let text = std::fs::read_to_string(&watched).unwrap_or_default();
                    let complete = text.rfind('\n').map_or(0, |end| end + 1);
                    for line in text.get(read..complete).unwrap_or_default().lines() {
                        if let Some((id, action)) = line.trim().split_once(' ') {
                            let response = NotificationResponse { notification_id: id.into(), action_id: (action != "-").then(|| action.into()) };
                            listeners.lock().unwrap_or_else(|poison| poison.into_inner()).retain(|sender| sender.send(response.clone()).is_ok());
                        }
                    }
                    read = read.max(complete);
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()?;
        Some(Self { folder, subscribers })
    }
}

impl Notifier for LabNotifier {
    fn post(&self, notification: Notification) -> ServiceResult<()> {
        let row = serde_json::json!({
            "t": now(),
            "id": notification.id,
            "summary": notification.title,
            "body": notification.body,
            "actions": notification.actions.iter().map(|action| serde_json::json!({"key": action.id, "title": action.title})).collect::<Vec<_>>(),
        });
        let mut out = OpenOptions::new().create(true).append(true).open(self.folder.join("notifications.jsonl")).map_err(|error| ServiceError::Failed(error.to_string()))?;
        writeln!(out, "{row}").map_err(|error| ServiceError::Failed(error.to_string()))
    }

    fn responses(&self) -> Events<NotificationResponse> {
        let (sender, events) = unbounded_channel();
        self.subscribers.lock().unwrap_or_else(|poison| poison.into_inner()).push(sender);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pcm_wav_reads_as_float_samples_with_its_format() {
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(22050u32.to_le_bytes());
        bytes.extend(44100u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(16384i16.to_le_bytes());
        bytes.extend((-32768i16).to_le_bytes());
        let (samples, format) = wav(&bytes).unwrap();
        assert_eq!(format, AudioFormat { sample_rate: 22050, channels: 1 });
        assert_eq!(samples, [0.5, -1.0]);
    }
}
