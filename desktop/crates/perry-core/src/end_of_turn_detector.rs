use crate::text;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    SpeechStarted,
    Silence { since: f64, progress: f64 },
    Commit(CommitReason),
    Abort(AbortReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitReason {
    Silence,
    HardCap,
    TurnCap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbortReason {
    NoSpeech,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parameters {
    pub onset_decibels: f64,
    pub voiced_decibels: f64,
    pub onset_duration: f64,
    pub base_silence: f64,
    pub unpunctuated_silence: f64,
    pub continuation_silence: f64,
    pub clear_end_silence: f64,
    pub hard_cap: f64,
    pub no_speech_abort: f64,
    pub turn_cap: f64,
    pub widening: f64,
    pub max_widenings: u32,
    pub near_miss: f64,
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            onset_decibels: 9.0,
            voiced_decibels: 6.0,
            onset_duration: 0.12,
            base_silence: 0.7,
            unpunctuated_silence: 1.0,
            continuation_silence: 1.2,
            clear_end_silence: 0.5,
            hard_cap: 2.5,
            no_speech_abort: 8.0,
            turn_cap: 60.0,
            widening: 0.3,
            max_widenings: 3,
            near_miss: 0.6,
        }
    }
}

pub const CONTINUATION_WORDS: [&str; 25] = [
    "and", "but", "so", "or", "um", "uh", "er", "like", "then", "because", "to", "the", "a", "an", "of", "for", "with",
    "my", "your", "in", "on", "at", "is", "are", "i",
];

/// Decides when a spoken turn has ended, from audio levels and live transcripts.
#[derive(Debug, Clone, PartialEq)]
pub struct EndOfTurnDetector {
    pub parameters: Parameters,
    finished: bool,
    widenings: u32,
    started_at: f64,
    floor: Option<f64>,
    loud_since: Option<f64>,
    speaking: bool,
    last_voice_at: f64,
    last_word_end: f64,
    transcript: String,
    silence_progress: f64,
}

fn decibels(rms: f64) -> f64 {
    20.0 * rms.max(1e-7).log10()
}

impl EndOfTurnDetector {
    pub fn new(started_at: f64, noise_floor: Option<f64>, parameters: Parameters) -> Self {
        Self {
            parameters,
            finished: false,
            widenings: 0,
            started_at,
            floor: noise_floor.map(decibels),
            loud_since: None,
            speaking: false,
            last_voice_at: 0.0,
            last_word_end: 0.0,
            transcript: String::new(),
            silence_progress: 0.0,
        }
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    pub fn widenings(&self) -> u32 {
        self.widenings
    }

    pub fn required_silence(&self) -> f64 {
        let text = text::trim(&self.transcript);
        let words: Vec<&str> = text.split(char::is_whitespace).filter(|word| !word.is_empty()).collect();
        let last = words
            .last()
            .map(|word| word.to_lowercase().trim_matches(text::is_punctuation).to_owned())
            .unwrap_or_default();
        let ended = text::has_suffix(text, ".") || text::has_suffix(text, "?") || text::has_suffix(text, "!");
        let base = if text::has_suffix(text, ",") || CONTINUATION_WORDS.contains(&last.as_str()) {
            self.parameters.continuation_silence
        } else if ended {
            if words.len() >= 4 { self.parameters.clear_end_silence } else { self.parameters.base_silence }
        } else if text.is_empty() {
            self.parameters.base_silence
        } else {
            self.parameters.unpunctuated_silence
        };
        (base + self.parameters.widening * f64::from(self.widenings)).min(self.parameters.hard_cap)
    }

    pub fn frame(&mut self, t: f64, rms: f64) -> Option<Event> {
        if self.finished {
            return None;
        }
        let level = decibels(rms);
        let floor = self.floor.unwrap_or(level);
        let loud = level > floor + self.parameters.onset_decibels;
        let voiced = level > floor + self.parameters.voiced_decibels;
        if !voiced {
            self.floor = Some(floor + (level - floor) * if level < floor { 0.3 } else { 0.02 });
        }

        if !self.speaking {
            if loud {
                let since = *self.loud_since.get_or_insert(t);
                if t - since >= self.parameters.onset_duration {
                    return Some(self.start_speech(t));
                }
            } else {
                self.loud_since = None;
            }
            if t - self.started_at >= self.parameters.no_speech_abort {
                return Some(self.finish(Event::Abort(AbortReason::NoSpeech)));
            }
            return None;
        }

        if t - self.started_at >= self.parameters.turn_cap {
            return Some(self.finish(Event::Commit(CommitReason::TurnCap)));
        }
        if voiced {
            self.heard_voice(t);
            return None;
        }
        let since = self.last_voice_at.max(self.last_word_end);
        let elapsed = t - since;
        if elapsed >= self.parameters.hard_cap {
            return Some(self.finish(Event::Commit(CommitReason::HardCap)));
        }
        let required = self.required_silence();
        if elapsed >= required {
            return Some(self.finish(Event::Commit(CommitReason::Silence)));
        }
        self.silence_progress = self.silence_progress.max(elapsed / required);
        Some(Event::Silence { since, progress: elapsed / required })
    }

    pub fn transcript(&mut self, t: f64, text: &str, last_word_end: f64) -> Option<Event> {
        if self.finished || text::trim(text).is_empty() {
            return None;
        }
        self.transcript = text.to_owned();
        if last_word_end > self.last_word_end {
            self.last_word_end = last_word_end;
        }
        if self.speaking { None } else { Some(self.start_speech(t)) }
    }

    fn start_speech(&mut self, t: f64) -> Event {
        self.speaking = true;
        self.last_voice_at = t;
        Event::SpeechStarted
    }

    fn heard_voice(&mut self, t: f64) {
        if self.silence_progress >= self.parameters.near_miss && self.widenings < self.parameters.max_widenings {
            self.widenings += 1;
        }
        self.silence_progress = 0.0;
        self.last_voice_at = t;
    }

    fn finish(&mut self, event: Event) -> Event {
        self.finished = true;
        event
    }
}
