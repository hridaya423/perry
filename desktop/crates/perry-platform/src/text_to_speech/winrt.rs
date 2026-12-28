use ::windows::Media::SpeechSynthesis::SpeechSynthesizer;
use ::windows::Storage::Streams::DataReader;
use ::windows::core::HSTRING;
use tokio::sync::mpsc::unbounded_channel;

use super::{SpeechPcm, TextToSpeech, Voice};
use crate::audio_output::decode_wav;
use crate::service::{Events, ServiceError, ServiceResult};

/// The voices installed with Windows, through `Windows.Media.SpeechSynthesis`: what Perry speaks
/// with until its own voice is downloaded, as the Mac speaks with the system voice.
pub struct WindowsTextToSpeech;

fn synthesize(text: &str, voice: Option<&str>, rate: f64) -> ::windows::core::Result<Vec<u8>> {
    crate::com::keep_open();
    let synthesizer = SpeechSynthesizer::new()?;
    if let Some(voice) = voice
        && let Some(found) = SpeechSynthesizer::AllVoices()?.into_iter().find(|info| info.Id().is_ok_and(|id| id == voice))
    {
        synthesizer.SetVoice(&found)?;
    }
    synthesizer.Options()?.SetSpeakingRate(rate.clamp(0.5, 2.0))?;
    let stream = synthesizer.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
    let size = u32::try_from(stream.Size()?).unwrap_or(u32::MAX);
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

impl TextToSpeech for WindowsTextToSpeech {
    fn voices(&self) -> Vec<Voice> {
        crate::com::keep_open();
        let Ok(voices) = SpeechSynthesizer::AllVoices() else { return Vec::new() };
        voices
            .into_iter()
            .filter_map(|info| {
                Some(Voice {
                    id: info.Id().ok()?.to_string(),
                    name: info.DisplayName().ok()?.to_string(),
                    language: info.Language().ok()?.to_string(),
                    is_premium: false,
                })
            })
            .collect()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        let (sender, receiver) = unbounded_channel();
        let (text, voice) = (text.to_owned(), voice.map(str::to_owned));
        std::thread::Builder::new()
            .name("perry-system-voice".into())
            .spawn(move || {
                let result = synthesize(&text, voice.as_deref(), rate)
                    .map_err(|error| ServiceError::Failed(error.message()))
                    .and_then(|bytes| decode_wav(&bytes).ok_or_else(|| ServiceError::Failed("Windows returned speech Perry can’t read.".into())))
                    .map(|(samples, sample_rate)| SpeechPcm { samples, sample_rate });
                let _ = sender.send(result);
            })
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(receiver)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_voice_turns_a_sentence_into_samples() {
        let voices = WindowsTextToSpeech.voices();
        assert!(!voices.is_empty());
        let mut events = WindowsTextToSpeech.speak("Hello from Perry.", Some(&voices[0].id), 1.0).unwrap();
        let pcm = events.blocking_recv().unwrap().unwrap();
        assert!(pcm.sample_rate >= 8_000);
        assert!(pcm.samples.len() > pcm.sample_rate as usize / 2);
        assert!(pcm.samples.iter().any(|sample| sample.abs() > 0.01));
    }
}
