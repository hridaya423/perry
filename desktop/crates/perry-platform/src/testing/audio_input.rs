use std::sync::Mutex;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::audio_input::{AudioCapture, AudioDevice, AudioFormat, AudioFrames, AudioInput, AudioRouteEvent};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::testing::events::EventSource;

/// Starts captures whose frames the test sends through `feed`.
#[derive(Debug, Default)]
pub struct ScriptedAudioInput {
    pub devices: Vec<AudioDevice>,
    pub default_device: Option<AudioDevice>,
    pub denied: bool,
    pub started: Mutex<Vec<(Option<AudioDevice>, AudioFormat)>>,
    feeds: Mutex<Vec<UnboundedSender<AudioFrames>>>,
    routes: EventSource<AudioRouteEvent>,
}

impl ScriptedAudioInput {
    /// Sends frames to every running capture; returns how many received them.
    pub fn feed(&self, frames: AudioFrames) -> usize {
        let mut feeds = self.feeds.lock().unwrap();
        feeds.retain(|sender| sender.send(frames.clone()).is_ok());
        feeds.len()
    }

    pub fn send_route(&self, event: AudioRouteEvent) {
        self.routes.send(event);
    }
}

struct ScriptedCapture {
    frames: Events<AudioFrames>,
}

impl AudioCapture for ScriptedCapture {
    fn frames(&mut self) -> &mut Events<AudioFrames> {
        &mut self.frames
    }

    fn stop(&mut self) {
        self.frames.close();
    }
}

impl AudioInput for ScriptedAudioInput {
    fn devices(&self) -> Vec<AudioDevice> {
        self.devices.clone()
    }

    fn default_device(&self) -> Option<AudioDevice> {
        self.default_device.clone()
    }

    fn start(&self, device: Option<&AudioDevice>, format: AudioFormat) -> ServiceResult<Box<dyn AudioCapture>> {
        if self.denied {
            return Err(ServiceError::Denied("microphone access is off".into()));
        }
        self.started.lock().unwrap().push((device.cloned(), format));
        let (sender, frames) = unbounded_channel();
        self.feeds.lock().unwrap().push(sender);
        Ok(Box::new(ScriptedCapture { frames }))
    }

    fn route_events(&self) -> Events<AudioRouteEvent> {
        self.routes.subscribe()
    }
}
