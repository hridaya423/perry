//! Speakers, in place of AVAudioPlayer and NSSound.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::audio_input::{AudioFormat, Conformer};
use crate::service::{ServiceError, ServiceResult};

pub trait PlaybackHandle: Send {
    fn is_playing(&self) -> bool;
    fn stop(&mut self);
}

pub trait AudioOutput: Send + Sync {
    fn play(&self, samples: Vec<f32>, sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>>;
    fn play_cue(&self, file: &Path) -> ServiceResult<()>;
    fn stop_all(&self);
    /// `AVAudioSession`'s route on the Mac: whether the default output exists, is muted, and is
    /// a Bluetooth device. An output that cannot be read reports itself available and unmuted.
    fn route(&self) -> AudioRoute {
        AudioRoute::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioRoute {
    pub available: bool,
    pub muted: bool,
    pub bluetooth: bool,
}

impl Default for AudioRoute {
    fn default() -> Self {
        Self { available: true, muted: false, bluetooth: false }
    }
}

/// Mono samples on the default output device through cpal. Each playback has its own stream on
/// its own thread, which ends when the samples run out or the playback is stopped.
#[derive(Default)]
pub struct SystemAudioOutput {
    playing: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
}

struct SystemPlayback {
    stopped: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

impl PlaybackHandle for SystemPlayback {
    fn is_playing(&self) -> bool {
        !self.stopped.load(Ordering::SeqCst) && !self.finished.load(Ordering::SeqCst)
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl AudioOutput for SystemAudioOutput {
    fn play(&self, samples: Vec<f32>, sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>> {
        let stopped = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        {
            let mut playing = lock(&self.playing);
            playing.retain(|flag| Arc::strong_count(flag) > 1);
            playing.push(stopped.clone());
        }
        let (opened, opening) = std::sync::mpsc::channel();
        let (stop_flag, done_flag) = (stopped.clone(), finished.clone());
        std::thread::Builder::new()
            .name("perry-playback".into())
            .spawn(move || {
                let result = play_on_thread(samples, sample_rate, &stop_flag, &done_flag, &opened);
                if let Err(error) = result {
                    let _ = opened.send(Err(error));
                }
                done_flag.store(true, Ordering::SeqCst);
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        opening.recv().map_err(|_| ServiceError::Failed("the playback thread ended".into()))??;
        Ok(Box::new(SystemPlayback { stopped, finished }))
    }

    fn play_cue(&self, file: &Path) -> ServiceResult<()> {
        let bytes = std::fs::read(file).map_err(|error| ServiceError::Failed(error.to_string()))?;
        let (samples, rate) = decode_wav(&bytes)
            .ok_or_else(|| ServiceError::Failed(format!("{} is not a PCM WAV file", file.display())))?;
        self.play(samples, rate).map(drop)
    }

    fn stop_all(&self) {
        for flag in lock(&self.playing).drain(..) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn route(&self) -> AudioRoute {
        system_route().unwrap_or_default()
    }
}

/// The PulseAudio or PipeWire default sink, through `pactl`.
#[cfg(target_os = "linux")]
fn system_route() -> Option<AudioRoute> {
    let pactl = |arguments: &[&str]| {
        let output = std::process::Command::new("pactl")
            .args(arguments)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    let sink = pactl(&["get-default-sink"])?;
    if sink.is_empty() || sink == "auto_null" {
        return Some(AudioRoute { available: false, muted: false, bluetooth: false });
    }
    let muted = pactl(&["get-sink-mute", &sink]).is_some_and(|line| sink_is_muted(&line));
    Some(AudioRoute { available: true, muted, bluetooth: sink.starts_with("bluez_") })
}

#[cfg(any(target_os = "linux", test))]
fn sink_is_muted(line: &str) -> bool {
    line.split_once(':').is_some_and(|(_, value)| value.trim() == "yes")
}

/// The console render endpoint's mute through `IAudioEndpointVolume`; no endpoint means no output.
#[cfg(windows)]
fn system_route() -> Option<AudioRoute> {
    use ::windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use ::windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
    use ::windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return Some(AudioRoute { available: false, muted: false, bluetooth: false });
        };
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(AudioRoute { available: true, muted: volume.GetMute().ok()?.as_bool(), bluetooth: false })
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_route() -> Option<AudioRoute> {
    None
}

fn play_on_thread(
    samples: Vec<f32>,
    sample_rate: u32,
    stopped: &AtomicBool,
    finished: &Arc<AtomicBool>,
    opened: &std::sync::mpsc::Sender<ServiceResult<()>>,
) -> ServiceResult<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let failed = |error: cpal::Error| ServiceError::Failed(error.to_string());
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| ServiceError::NotAvailable("no speaker is available".into()))?;
    let supported = device.default_output_config().map_err(failed)?;
    let config = supported.config();
    let converted = Conformer::new(
        AudioFormat { sample_rate, channels: 1 },
        AudioFormat { sample_rate: config.sample_rate, channels: config.channels },
    )
    .push(&samples)
    .samples;
    let total = converted.len();
    let mut position = 0usize;
    let done = finished.clone();
    macro_rules! build {
        ($sample:ty) => {
            device.build_output_stream::<$sample, _, _>(
                config,
                move |data: &mut [$sample], _: &cpal::OutputCallbackInfo| {
                    for slot in data.iter_mut() {
                        let value = converted.get(position).copied().unwrap_or(0.0);
                        position += 1;
                        *slot = cpal::Sample::from_sample::<f32>(value);
                    }
                    if position >= total {
                        done.store(true, Ordering::SeqCst);
                    }
                },
                |_| {},
                None,
            )
        };
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build!(f32),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::U16 => build!(u16),
        other => return Err(ServiceError::NotAvailable(format!("unsupported speaker format {other:?}"))),
    }
    .map_err(failed)?;
    stream.play().map_err(failed)?;
    let _ = opened.send(Ok(()));
    while !stopped.load(Ordering::SeqCst) && !finished.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

/// Mono samples and the rate of a PCM WAV file (8, 16, 24 or 32-bit integer, or 32-bit float).
/// Channels after the first are dropped.
pub fn decode_wav(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    if bytes.get(0..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut position = 12;
    let mut format: Option<(u16, u16, u32, u16)> = None;
    while position + 8 <= bytes.len() {
        let id = &bytes[position..position + 4];
        let size = u32::from_le_bytes(bytes[position + 4..position + 8].try_into().ok()?) as usize;
        let body = bytes.get(position + 8..(position + 8 + size).min(bytes.len()))?;
        if id == b"fmt " {
            let word = |at: usize| Some(u16::from_le_bytes(body.get(at..at + 2)?.try_into().ok()?));
            let tag = word(0)?;
            let channels = word(2)?;
            let rate = u32::from_le_bytes(body.get(4..8)?.try_into().ok()?);
            let bits = word(14)?;
            let tag = if tag == 0xFFFE { word(24)? } else { tag };
            format = Some((tag, channels, rate, bits));
        } else if id == b"data" {
            let (tag, channels, rate, bits) = format?;
            let width = usize::from(bits / 8);
            let stride = width * usize::from(channels.max(1));
            if width == 0 || stride == 0 {
                return None;
            }
            let samples = body
                .chunks_exact(stride)
                .map(|frame| {
                    let sample = &frame[..width];
                    match (tag, bits) {
                        (3, 32) => Some(f32::from_le_bytes(sample.try_into().ok()?)),
                        (1, 8) => Some((f32::from(sample[0]) - 128.0) / 128.0),
                        (1, 16) => Some(f32::from(i16::from_le_bytes(sample.try_into().ok()?)) / 32_768.0),
                        (1, 24) => {
                            Some((i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) >> 8) as f32 / 8_388_608.0)
                        }
                        (1, 32) => Some(i32::from_le_bytes(sample.try_into().ok()?) as f32 / 2_147_483_648.0),
                        _ => None,
                    }
                })
                .collect::<Option<Vec<f32>>>()?;
            return Some((samples, rate));
        }
        position += 8 + size + (size & 1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(bits: u16, tag: u16, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&22_050u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn pcm_wav_files_decode_to_mono_floats() {
        let pcm16: Vec<u8> = [16_384i16, -32_768, 0, 0].iter().flat_map(|value| value.to_le_bytes()).collect();
        assert_eq!(decode_wav(&wav(16, 1, 2, &pcm16)), Some((vec![0.5, 0.0], 22_050)));
        let float: Vec<u8> = [0.25f32].iter().flat_map(|value| value.to_le_bytes()).collect();
        assert_eq!(decode_wav(&wav(32, 3, 1, &float)), Some((vec![0.25], 22_050)));
        assert_eq!(decode_wav(b"not a wav file at all"), None);
    }

    #[test]
    fn pactl_mute_lines_read_as_muted_only_when_yes() {
        assert!(sink_is_muted("Mute: yes"));
        assert!(!sink_is_muted("Mute: no"));
        assert!(!sink_is_muted(""));
    }
}
