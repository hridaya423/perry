//! The system voice on Linux: `espeak-ng`, or `espeak`, writing a WAV file to its output.
//! `spd-say` is not used: it plays through speech-dispatcher itself, so Perry could neither
//! stop the speech nor keep it out of its own microphone.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

use tokio::sync::mpsc::unbounded_channel;

use super::{SpeechPcm, TextToSpeech, Voice};
use crate::audio_output::decode_wav;
use crate::child_process::{end_with_this_process, is_executable_file};
use crate::service::{Events, ServiceError, ServiceResult};

const PROGRAMS: [&str; 2] = ["espeak-ng", "espeak"];
/// espeak's own default speed.
const WORDS_PER_MINUTE: f64 = 175.0;
const MISSING: &str =
    "This system has no speech program. Install espeak-ng, or download Perry’s voice in Settings > Voice.";

/// [`TextToSpeech`] through the installed speech program, looked for on each request, so one
/// installed while Perry runs is used at once.
#[derive(Debug)]
pub struct LinuxSystemTextToSpeech {
    search_path: OsString,
    voices: Mutex<Vec<Voice>>,
}

impl Default for LinuxSystemTextToSpeech {
    fn default() -> Self {
        Self::with_search_path(std::env::var_os("PATH").unwrap_or_default())
    }
}

impl LinuxSystemTextToSpeech {
    /// Looks for the speech program in the folders of `search_path`, written as `PATH` is.
    pub fn with_search_path(search_path: OsString) -> Self {
        Self { search_path, voices: Mutex::default() }
    }

    fn program(&self) -> Option<PathBuf> {
        PROGRAMS.iter().find_map(|name| {
            std::env::split_paths(&self.search_path)
                .map(|folder| folder.join(name))
                .find(|candidate| is_executable_file(candidate))
        })
    }
}

fn listed_voices(program: &Path) -> Vec<Voice> {
    Command::new(program)
        .arg("--voices")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_voices(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

/// The table `--voices` prints: priority, language, age and gender, name, file.
fn parse_voices(table: &str) -> Vec<Voice> {
    table
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            fields.next()?.parse::<u32>().ok()?;
            let language = fields.next()?;
            let name = fields.nth(1)?;
            Some(Voice {
                id: language.to_owned(),
                name: name.replace('_', " "),
                language: language.to_owned(),
                is_premium: false,
            })
        })
        .collect()
}

fn synthesize(program: &Path, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<SpeechPcm> {
    let failed = |error: std::io::Error| ServiceError::Failed(format!("The system voice failed: {error}"));
    let mut command = Command::new(program);
    let speed = (WORDS_PER_MINUTE * rate.clamp(0.5, 2.0)).round() as u32;
    command.args(["--stdin", "--stdout", "-s", &speed.to_string()]);
    if let Some(voice) = voice {
        command.args(["-v", voice]);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    end_with_this_process(&mut command);
    let mut child = command.spawn().map_err(failed)?;
    let input = child.stdin.take();
    let output = std::thread::scope(|scope| {
        scope.spawn(move || {
            if let Some(mut input) = input {
                let _ = input.write_all(text.as_bytes());
            }
        });
        child.wait_with_output()
    })
    .map_err(failed)?;
    if !output.status.success() {
        return Err(ServiceError::Failed(format!(
            "The system voice failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    decode_speech(&output.stdout)
}

/// The program writes its header before it knows the length, so the sizes in it overstate
/// the data; [`decode_wav`] reads what is there.
fn decode_speech(bytes: &[u8]) -> ServiceResult<SpeechPcm> {
    decode_wav(bytes)
        .filter(|(samples, sample_rate)| !samples.is_empty() && *sample_rate > 0)
        .map(|(samples, sample_rate)| SpeechPcm { samples, sample_rate })
        .ok_or_else(|| ServiceError::Failed("The system voice returned speech Perry can’t read.".into()))
}

impl TextToSpeech for LinuxSystemTextToSpeech {
    fn voices(&self) -> Vec<Voice> {
        let Some(program) = self.program() else { return Vec::new() };
        let mut voices = self.voices.lock().unwrap_or_else(PoisonError::into_inner);
        if voices.is_empty() {
            *voices = listed_voices(&program);
        }
        voices.clone()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        let program = self.program().ok_or_else(|| ServiceError::NotAvailable(MISSING.into()))?;
        let voice = voice.filter(|wanted| self.voices().iter().any(|known| known.id == *wanted)).map(str::to_owned);
        let (sender, receiver) = unbounded_channel();
        let text = text.to_owned();
        std::thread::Builder::new()
            .name("perry-system-voice".into())
            .spawn(move || {
                let _ = sender.send(synthesize(&program, &text, voice.as_deref(), rate));
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(receiver)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A mono 16-bit WAV whose sizes are the placeholders espeak-ng writes to a pipe.
    fn streamed_wav(samples: &[i16]) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(0x7fff_f024u32.to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend([1, 0, 1, 0]);
        bytes.extend(22_050u32.to_le_bytes());
        bytes.extend(44_100u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend(0x7fff_f000u32.to_le_bytes());
        for sample in samples {
            bytes.extend(sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn a_streamed_wav_with_placeholder_sizes_decodes_to_what_arrived() {
        let pcm = decode_speech(&streamed_wav(&[16_384, -32_768])).unwrap();
        assert_eq!(pcm, SpeechPcm { samples: vec![0.5, -1.0], sample_rate: 22_050 });
        assert!(matches!(decode_speech(&streamed_wav(&[])), Err(ServiceError::Failed(_))));
        assert!(matches!(decode_speech(b"not audio"), Err(ServiceError::Failed(_))));
    }

    #[test]
    fn without_a_speech_program_there_are_no_voices_and_speaking_says_what_to_install() {
        let folder = tempfile::tempdir().unwrap();
        let speech = LinuxSystemTextToSpeech::with_search_path(folder.path().into());
        assert!(speech.voices().is_empty());
        match speech.speak("Hello.", None, 1.0) {
            Err(ServiceError::NotAvailable(message)) => assert!(message.contains("espeak-ng")),
            other => panic!("expected NotAvailable, got {other:?}"),
        }
    }

    #[test]
    fn an_installed_program_is_found_listed_and_spoken_through() {
        let folder = tempfile::tempdir().unwrap();
        let speech = LinuxSystemTextToSpeech::with_search_path(folder.path().into());
        let wav = folder.path().join("speech.wav");
        std::fs::write(&wav, streamed_wav(&[16_384; 8])).unwrap();
        let program = folder.path().join("espeak-ng");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = --voices ]; then\n  echo 'Pty Language Age/Gender VoiceName File'\n  echo ' 5  en-gb --/M English_(Great_Britain) gmw/en'\n  exit 0\nfi\n/bin/cat >/dev/null\nexec /bin/cat '{}'\n",
            wav.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let voices = speech.voices();
        assert_eq!(voices.len(), 1);
        assert_eq!((voices[0].id.as_str(), voices[0].name.as_str()), ("en-gb", "English (Great Britain)"));
        let mut events = speech.speak("-v is text, not a flag.", Some("af_heart"), 1.0).unwrap();
        assert_eq!(events.blocking_recv().unwrap().unwrap().samples.len(), 8);
    }
}
