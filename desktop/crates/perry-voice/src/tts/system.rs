//! Choosing a system voice (`App/Voice/SpeechOutput.swift:43-76`, `:178-181`).

use perry_platform::text_to_speech::Voice;

use crate::language::language_code;

/// `AVSpeechSynthesisVoiceQuality`, best last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VoiceQuality {
    Default,
    Enhanced,
    Premium,
}

/// The platform reports only whether a voice is premium.
pub fn quality(voice: &Voice) -> VoiceQuality {
    if voice.is_premium { VoiceQuality::Premium } else { VoiceQuality::Default }
}

/// `isNatural(identifier:quality:)`: premium or enhanced, and none of the
/// robotic families.
pub fn is_natural(identifier: &str, quality: VoiceQuality) -> bool {
    let identifier = identifier.to_lowercase();
    matches!(quality, VoiceQuality::Premium | VoiceQuality::Enhanced)
        && !identifier.contains("siri")
        && !identifier.contains("eloquence")
        && !identifier.contains("speech.synthesis")
        && !identifier.contains("compact")
}

pub fn is_natural_voice(voice: &Voice) -> bool {
    is_natural(&voice.id, quality(voice))
}

pub fn natural_voices(voices: &[Voice]) -> Vec<Voice> {
    voices.iter().filter(|voice| is_natural_voice(voice)).cloned().collect()
}

/// `recommendedSpeechVoices(from:languageCode:limit:)`: natural voices in the
/// language, best quality first, then the user's region, then by name, one
/// per name.
pub fn recommended_speech_voices(voices: &[Voice], language: &str, region: Option<&str>, limit: usize) -> Vec<Voice> {
    let mut natural: Vec<Voice> = natural_voices(voices)
        .into_iter()
        .filter(|voice| language_code(&voice.language).as_deref() == Some(language))
        .collect();
    let local = |voice: &Voice| region.is_some_and(|region| voice_region(&voice.language).as_deref() == Some(region));
    natural.sort_by(|left, right| {
        quality(right)
            .cmp(&quality(left))
            .then_with(|| local(right).cmp(&local(left)))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    let mut seen = std::collections::HashSet::new();
    natural.into_iter().filter(|voice| seen.insert(voice.name.clone())).take(limit).collect()
}

fn voice_region(language: &str) -> Option<String> {
    language.split(['-', '_']).nth(1).map(str::to_uppercase)
}

/// `resolveSpeakingVoice(for:preferences:)`: the chosen natural voice, else
/// the best natural voice for the language, else none: Perry stays silent
/// rather than use a robotic voice.
pub fn speaking_voice(voices: &[Voice], selected: Option<&str>, language: &str, region: Option<&str>) -> Option<Voice> {
    let natural = natural_voices(voices);
    if let Some(selected) = selected
        && let Some(voice) = natural.iter().find(|voice| voice.id == selected)
    {
        return Some(voice.clone());
    }
    recommended_speech_voices(&natural, language, region, 1).into_iter().next()
}

/// `speechRate(for:)`: the rate multiplier as `AVSpeechUtterance.rate`.
pub fn speech_rate(multiplier: f64) -> f32 {
    let clamped = multiplier.clamp(0.5, 1.5);
    (0.42 + ((clamped - 0.5) / 1.0) * 0.24) as f32
}

/// A system voice spoken through the same player as the neural voices, in
/// place of `AVSpeechSynthesizer`: the platform's PCM is resampled to the
/// player's 24 kHz 16-bit format.
#[derive(Clone)]
pub struct SystemVoice {
    pub engine: std::sync::Arc<dyn perry_platform::text_to_speech::TextToSpeech>,
    pub voice: String,
    pub rate: f64,
}

impl super::neural::NeuralVoice for SystemVoice {
    fn spells_numbers(&self) -> bool {
        false
    }

    fn warm(&self) {
        self.engine.warm();
    }

    fn audio(&self, text: &str, _previous: Option<&str>) -> super::neural::NeuralAudio {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        match self.engine.speak(text, Some(&self.voice), self.rate.clamp(0.5, 1.5)) {
            Ok(mut pcm) => {
                tokio::spawn(async move {
                    while let Some(chunk) = pcm.recv().await {
                        let message = chunk
                            .map(|chunk| pcm16(&resampled(&chunk.samples, chunk.sample_rate)))
                            .map_err(|error| super::neural::NeuralSpeechError::new(error.to_string()));
                        if sender.send(message).is_err() {
                            return;
                        }
                    }
                });
            }
            Err(error) => {
                let _ = sender.send(Err(super::neural::NeuralSpeechError::new(error.to_string())));
            }
        }
        receiver
    }
}

fn resampled(samples: &[f32], rate: u32) -> Vec<f32> {
    let target = super::player::SAMPLE_RATE;
    if rate == target || rate == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let step = f64::from(rate) / f64::from(target);
    let count = (samples.len() as f64 / step).floor() as usize;
    (0..count)
        .map(|index| {
            let position = index as f64 * step;
            let low = position.floor() as usize;
            let high = (low + 1).min(samples.len() - 1);
            let fraction = (position - low as f64) as f32;
            samples[low] * (1.0 - fraction) + samples[high] * fraction
        })
        .collect()
}

fn pcm16(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|sample| ((sample.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes()).collect()
}
