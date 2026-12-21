//! `App/Voice/MicCapture.swift` and `MicrophoneDevices.swift`, over the
//! platform's `AudioInput`.

pub mod meter;

use std::cell::RefCell;
use std::future::poll_fn;
use std::rc::Rc;

use perry_platform::audio_input::{AudioCapture, AudioDevice, AudioFormat, AudioFrames, AudioInput};
use perry_platform::service::ServiceError;
use tokio::task::JoinHandle;

use crate::stt::DictationError;

/// What the speech engines take: 16 kHz mono.
pub const SPEECH_FORMAT: AudioFormat = AudioFormat { sample_rate: 16_000, channels: 1 };

/// `DictationInputDevice`. `id` is [`device_number`] of the platform device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationInputDevice {
    pub id: u32,
    pub name: String,
    pub is_built_in: bool,
}

/// The number a device is stored under in `perry.dictation.inputDeviceID`:
/// FNV-1a of the platform's device ID, stable across launches.
pub fn device_number(device: &AudioDevice) -> u32 {
    device.id.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// Name fragments of a computer's own microphone, per system.
pub const BUILT_IN_NAMES: &[&str] = if cfg!(windows) {
    &["built-in", "internal", "microphone array"]
} else if cfg!(target_os = "linux") {
    &["built-in", "internal"]
} else {
    &["built-in", "internal", "macbook"]
};

/// `MicrophoneDeviceSelector.isBuiltIn(name:)`.
pub fn is_built_in(name: &str) -> bool {
    let lowered = name.to_lowercase();
    BUILT_IN_NAMES.iter().any(|fragment| lowered.contains(fragment))
}

/// `DictationController.availableInputDevices()`.
pub fn available_input_devices(input: &dyn AudioInput) -> Vec<DictationInputDevice> {
    input
        .devices()
        .iter()
        .map(|device| DictationInputDevice {
            id: device_number(device),
            name: if device.name.is_empty() { "Unknown microphone".into() } else { device.name.clone() },
            is_built_in: is_built_in(&device.name),
        })
        .collect()
}

/// `MicrophoneDeviceSelector.preferredDeviceID()`: the built-in microphone, else the first.
pub fn preferred_device(input: &dyn AudioInput) -> Option<AudioDevice> {
    let devices = input.devices();
    devices.iter().find(|device| is_built_in(&device.name)).or(devices.first()).cloned()
}

pub fn device_with_number(input: &dyn AudioInput, number: u32) -> Option<AudioDevice> {
    input.devices().into_iter().find(|device| device_number(device) == number)
}

/// `MicCapture.rms(_:)`: the root mean square of the first channel.
pub fn rms(frames: &AudioFrames) -> f64 {
    let channels = usize::from(frames.format.channels.max(1));
    let count = frames.samples.len() / channels;
    if count == 0 {
        return 0.0;
    }
    let sum: f64 = frames.samples.iter().step_by(channels).map(|sample| f64::from(*sample).powi(2)).sum();
    (sum / count as f64).sqrt()
}

type Capture = Rc<RefCell<Option<Box<dyn AudioCapture>>>>;

/// One open microphone. `stop` closes it at once; dropping it does too.
#[derive(Default)]
pub struct MicCapture {
    capture: Option<Capture>,
    reader: Option<JoinHandle<()>>,
}

impl MicCapture {
    pub fn is_running(&self) -> bool {
        self.capture.as_ref().is_some_and(|capture| capture.borrow().is_some())
    }

    /// Opens `device` (the default when `None`) and hands every buffer to
    /// `on_frames` on the main actor. A device the platform refuses comes back
    /// as an error, never a panic.
    pub fn start(
        &mut self,
        input: &dyn AudioInput,
        device: Option<&AudioDevice>,
        mut on_frames: impl FnMut(AudioFrames) + 'static,
    ) -> Result<(), DictationError> {
        self.stop();
        let capture = input.start(device, SPEECH_FORMAT).map_err(|error| match error {
            ServiceError::Denied(_) => DictationError::PermissionDenied,
            ServiceError::NotAvailable(_) if device.is_some() => DictationError::DeviceUnavailable,
            ServiceError::NotAvailable(_) => DictationError::Unavailable,
            ServiceError::Failed(_) => DictationError::DeviceUnavailable,
        })?;
        let capture: Capture = Rc::new(RefCell::new(Some(capture)));
        let reading = capture.clone();
        self.reader = Some(tokio::task::spawn_local(async move {
            loop {
                let next = poll_fn(|context| match reading.borrow_mut().as_mut() {
                    Some(capture) => capture.frames().poll_recv(context),
                    None => std::task::Poll::Ready(None),
                })
                .await;
                match next {
                    Some(frames) => on_frames(frames),
                    None => break,
                }
            }
            reading.borrow_mut().take();
        }));
        self.capture = Some(capture);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(capture) = self.capture.take()
            && let Some(mut capture) = capture.borrow_mut().take()
        {
            capture.stop();
        }
        if let Some(reader) = self.reader.take() {
            reader.abort();
        }
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop();
    }
}
