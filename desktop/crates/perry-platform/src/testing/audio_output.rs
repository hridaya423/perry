use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::audio_output::{AudioOutput, PlaybackHandle};
use crate::service::ServiceResult;

#[derive(Debug, Default)]
pub struct RecordingAudioOutput {
    pub played: Mutex<Vec<(usize, u32)>>,
    pub cues: Mutex<Vec<PathBuf>>,
    playing: Arc<Mutex<usize>>,
}

impl RecordingAudioOutput {
    pub fn playing(&self) -> usize {
        *self.playing.lock().unwrap()
    }
}

struct RecordingHandle {
    stopped: bool,
    playing: Arc<Mutex<usize>>,
}

impl PlaybackHandle for RecordingHandle {
    fn is_playing(&self) -> bool {
        !self.stopped
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            *self.playing.lock().unwrap() -= 1;
        }
    }
}

impl AudioOutput for RecordingAudioOutput {
    fn play(&self, samples: Vec<f32>, sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>> {
        self.played.lock().unwrap().push((samples.len(), sample_rate));
        *self.playing.lock().unwrap() += 1;
        Ok(Box::new(RecordingHandle { stopped: false, playing: self.playing.clone() }))
    }

    fn play_cue(&self, file: &Path) -> ServiceResult<()> {
        self.cues.lock().unwrap().push(file.to_path_buf());
        Ok(())
    }

    fn stop_all(&self) {
        *self.playing.lock().unwrap() = 0;
    }
}
