//! Microphones, in place of AVAudioEngine input and Core Audio device lists.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::permissions::PermissionProbe;
use crate::service::{Events, ServiceError, ServiceResult};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_bluetooth: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Mono or interleaved 32-bit float samples.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioFrames {
    pub samples: Vec<f32>,
    pub format: AudioFormat,
    pub timestamp: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioRouteEvent {
    DefaultInputChanged(Option<AudioDevice>),
    DevicesChanged,
    Muted(bool),
}

pub trait AudioCapture: Send {
    fn frames(&mut self) -> &mut Events<AudioFrames>;
    fn stop(&mut self);
}

pub trait AudioInput: Send + Sync {
    fn devices(&self) -> Vec<AudioDevice>;
    fn default_device(&self) -> Option<AudioDevice>;
    fn start(&self, device: Option<&AudioDevice>, format: AudioFormat) -> ServiceResult<Box<dyn AudioCapture>>;
    fn route_events(&self) -> Events<AudioRouteEvent>;
}

/// Turns device buffers into the format a capture asked for: channels are mixed down or
/// repeated, and the rate is converted by linear interpolation. Every buffer a device delivers
/// passes through [`Conformer::push`], so recorded samples can be fed through the same path.
#[derive(Debug, Clone)]
pub struct Conformer {
    input: AudioFormat,
    output: AudioFormat,
    position: f64,
    previous: Vec<f32>,
    produced: u64,
}

impl Conformer {
    pub fn new(input: AudioFormat, output: AudioFormat) -> Self {
        Self { input, output, position: 0.0, previous: Vec::new(), produced: 0 }
    }

    fn mixed(&self, samples: &[f32]) -> Vec<f32> {
        let (from, to) = (usize::from(self.input.channels.max(1)), usize::from(self.output.channels.max(1)));
        if from == to {
            return samples.to_vec();
        }
        let mut mixed = Vec::with_capacity(samples.len() / from * to);
        for frame in samples.chunks_exact(from) {
            if to == 1 {
                mixed.push(frame.iter().sum::<f32>() / from as f32);
            } else {
                mixed.extend((0..to).map(|channel| frame[channel.min(from - 1)]));
            }
        }
        mixed
    }

    /// Conforms one device buffer of interleaved samples.
    pub fn push(&mut self, samples: &[f32]) -> AudioFrames {
        let channels = usize::from(self.output.channels.max(1));
        let mixed = self.mixed(samples);
        let timestamp = self.produced as f64 / f64::from(self.output.sample_rate.max(1));
        let samples = if self.input.sample_rate == self.output.sample_rate {
            mixed
        } else {
            let step = f64::from(self.input.sample_rate) / f64::from(self.output.sample_rate.max(1));
            let mut frames: Vec<f32> = self.previous.clone();
            frames.extend_from_slice(&mixed);
            let count = frames.len() / channels;
            let mut resampled = Vec::new();
            while self.position + 1.0 < count as f64 {
                let index = self.position.floor() as usize;
                let fraction = (self.position - index as f64) as f32;
                for channel in 0..channels {
                    let a = frames[index * channels + channel];
                    let b = frames[(index + 1) * channels + channel];
                    resampled.push(a + (b - a) * fraction);
                }
                self.position += step;
            }
            let keep = (self.position.floor() as usize).min(count);
            self.previous = frames[keep * channels..].to_vec();
            self.position -= keep as f64;
            resampled
        };
        self.produced += (samples.len() / channels) as u64;
        AudioFrames { samples, format: self.output, timestamp }
    }
}

/// The microphone through cpal: WASAPI on Windows, ALSA (with the PipeWire and PulseAudio
/// plugins) on Linux.
///
/// The microphone opens only in [`AudioInput::start`], only while the platform's microphone
/// permission is granted, and stays open only as long as the returned capture: `stop`, a
/// dropped capture, or a lost device closes it. While any capture is open, device changes are
/// polled every [`ROUTE_POLL`]; with none open nothing runs.
pub struct SystemAudioInput {
    permissions: Arc<dyn PermissionProbe>,
    routes: Arc<Mutex<Vec<UnboundedSender<AudioRouteEvent>>>>,
    open: Arc<AtomicUsize>,
}

pub const ROUTE_POLL: Duration = Duration::from_secs(2);

impl SystemAudioInput {
    pub fn new(permissions: Arc<dyn PermissionProbe>) -> Self {
        Self { permissions, routes: Arc::default(), open: Arc::default() }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn broadcast(routes: &Mutex<Vec<UnboundedSender<AudioRouteEvent>>>, event: AudioRouteEvent) {
    lock(routes).retain(|sender| sender.send(event.clone()).is_ok());
}

mod device {
    use cpal::traits::{DeviceTrait, HostTrait};

    use super::AudioDevice;

    pub fn describe(device: &cpal::Device) -> Option<AudioDevice> {
        let id = device.id().ok()?.to_string();
        let description = device.description().ok();
        let name = description.as_ref().map(|description| description.name().to_owned()).unwrap_or_default();
        let is_bluetooth =
            description.is_some_and(|description| description.interface_type() == cpal::InterfaceType::Bluetooth);
        Some(AudioDevice { id, name, is_bluetooth })
    }

    pub fn inputs() -> Vec<AudioDevice> {
        cpal::default_host()
            .input_devices()
            .map(|devices| devices.filter_map(|device| describe(&device)).collect())
            .unwrap_or_default()
    }

    pub fn default_input() -> Option<AudioDevice> {
        cpal::default_host().default_input_device().as_ref().and_then(describe)
    }

    pub fn find(device: Option<&AudioDevice>) -> Option<cpal::Device> {
        let host = cpal::default_host();
        match device {
            None => host.default_input_device(),
            Some(wanted) => host.input_devices().ok()?.find(|device| describe(device).is_some_and(|found| found.id == wanted.id)),
        }
    }
}

struct SystemCapture {
    frames: Events<AudioFrames>,
    stop: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AudioCapture for SystemCapture {
    fn frames(&mut self) -> &mut Events<AudioFrames> {
        &mut self.frames
    }

    fn stop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.frames.close();
    }
}

impl Drop for SystemCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn input_stream(
    device: &cpal::Device,
    format: AudioFormat,
    frames: UnboundedSender<AudioFrames>,
    lost: std::sync::mpsc::Sender<()>,
) -> ServiceResult<cpal::Stream> {
    use cpal::traits::DeviceTrait;
    let failed = |error: cpal::Error| ServiceError::Failed(error.to_string());
    let supported = device.default_input_config().map_err(failed)?;
    let config = supported.config();
    let mut conformer = Conformer::new(AudioFormat { sample_rate: config.sample_rate, channels: config.channels }, format);
    let on_error = move |error: cpal::Error| {
        if matches!(error.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::DeviceChanged) {
            let _ = lost.send(());
        }
    };
    macro_rules! build {
        ($sample:ty) => {
            device.build_input_stream::<$sample, _, _>(
                config,
                move |data: &[$sample], _: &cpal::InputCallbackInfo| {
                    let samples: Vec<f32> = data.iter().map(|sample| cpal::Sample::to_sample::<f32>(*sample)).collect();
                    let _ = frames.send(conformer.push(&samples));
                },
                on_error,
                None,
            )
        };
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build!(f32),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::U16 => build!(u16),
        cpal::SampleFormat::U8 => build!(u8),
        other => return Err(ServiceError::NotAvailable(format!("unsupported microphone format {other:?}"))),
    };
    stream.map_err(failed)
}

impl AudioInput for SystemAudioInput {
    fn devices(&self) -> Vec<AudioDevice> {
        device::inputs()
    }

    fn default_device(&self) -> Option<AudioDevice> {
        device::default_input()
    }

    fn start(&self, device: Option<&AudioDevice>, format: AudioFormat) -> ServiceResult<Box<dyn AudioCapture>> {
        if !self.permissions.check_microphone().is_usable() {
            return Err(ServiceError::Denied("microphone access is off".into()));
        }
        let wanted = device.cloned();
        let (sender, frames) = unbounded_channel();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let (opened, opening) = std::sync::mpsc::channel::<ServiceResult<()>>();
        let routes = self.routes.clone();
        let open = self.open.clone();
        let thread = std::thread::Builder::new()
            .name("perry-microphone".into())
            .spawn(move || {
                use cpal::traits::StreamTrait;
                let Some(found) = device::find(wanted.as_ref()) else {
                    let _ = opened.send(Err(ServiceError::NotAvailable("that microphone is not available".into())));
                    return;
                };
                let (lost, lost_signal) = std::sync::mpsc::channel();
                let stream = match input_stream(&found, format, sender, lost).and_then(|stream| {
                    stream.play().map_err(|error| ServiceError::Failed(error.to_string())).map(|()| stream)
                }) {
                    Ok(stream) => stream,
                    Err(error) => {
                        let _ = opened.send(Err(error));
                        return;
                    }
                };
                open.fetch_add(1, Ordering::SeqCst);
                let _ = opened.send(Ok(()));
                let mut known = (device::inputs(), device::default_input());
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(ROUTE_POLL) {
                    if lost_signal.try_recv().is_ok() {
                        broadcast(&routes, AudioRouteEvent::DevicesChanged);
                        break;
                    }
                    let now = (device::inputs(), device::default_input());
                    if now.1 != known.1 {
                        broadcast(&routes, AudioRouteEvent::DefaultInputChanged(now.1.clone()));
                    } else if now.0 != known.0 {
                        broadcast(&routes, AudioRouteEvent::DevicesChanged);
                    }
                    known = now;
                }
                drop(stream);
                open.fetch_sub(1, Ordering::SeqCst);
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        match opening.recv() {
            Ok(Ok(())) => Ok(Box::new(SystemCapture { frames, stop: Some(stop), thread: Some(thread) })),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => Err(ServiceError::Failed("the microphone thread ended".into())),
        }
    }

    fn route_events(&self) -> Events<AudioRouteEvent> {
        let (sender, receiver) = unbounded_channel();
        lock(&self.routes).push(sender);
        receiver
    }
}

impl SystemAudioInput {
    /// How many microphone streams are open right now.
    pub fn open_captures(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_48_khz_stereo_device_is_conformed_to_16_khz_mono() {
        let mut conformer = Conformer::new(
            AudioFormat { sample_rate: 48_000, channels: 2 },
            AudioFormat { sample_rate: 16_000, channels: 1 },
        );
        let mut total = 0;
        for _ in 0..10 {
            let buffer: Vec<f32> = (0..480).flat_map(|_| [0.5f32, -0.5]).chain((0..480).flat_map(|_| [1.0f32, 1.0])).collect();
            let frames = conformer.push(&buffer);
            assert_eq!(frames.format, AudioFormat { sample_rate: 16_000, channels: 1 });
            total += frames.samples.len();
            assert!(frames.samples.iter().all(|sample| (0.0..=1.0).contains(sample)));
        }
        assert!((3_195..=3_200).contains(&total), "{total} samples for 0.2 s");
    }

    #[test]
    fn a_matching_format_passes_through_with_running_timestamps() {
        let format = AudioFormat { sample_rate: 16_000, channels: 1 };
        let mut conformer = Conformer::new(format, format);
        assert_eq!(conformer.push(&[0.25; 160]).timestamp, 0.0);
        let second = conformer.push(&[0.25; 160]);
        assert_eq!(second.samples, vec![0.25; 160]);
        assert!((second.timestamp - 0.01).abs() < 1e-9);
    }

    struct Refusing;

    impl PermissionProbe for Refusing {
        fn check_accessibility(&self) -> bool {
            false
        }
        fn check_screen_recording(&self) -> crate::PermissionStatus {
            crate::PermissionStatus::Denied
        }
        fn check_input_monitoring(&self) -> bool {
            false
        }
        fn check_microphone(&self) -> crate::PermissionStatus {
            crate::PermissionStatus::Denied
        }
        fn request_microphone(&self) -> bool {
            false
        }
        fn platform(&self) -> crate::permissions::PlatformPermissions {
            unreachable!("not asked")
        }
    }

    #[test]
    fn the_microphone_never_opens_without_permission() {
        let input = SystemAudioInput::new(Arc::new(Refusing));
        let refused = input.start(None, AudioFormat { sample_rate: 16_000, channels: 1 });
        assert!(matches!(refused, Err(ServiceError::Denied(_))));
        assert_eq!(input.open_captures(), 0);
    }
}
