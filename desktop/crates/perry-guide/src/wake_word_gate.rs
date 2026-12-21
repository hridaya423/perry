//! `WakeWordGate.swift`.

use crate::text::alphanumeric_words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeWordGate {
    pub enabled: bool,
    pub phrase: String,
}

impl Default for WakeWordGate {
    fn default() -> Self {
        Self::new(false, Self::DEFAULT_PHRASE)
    }
}

impl WakeWordGate {
    pub const DEFAULT_PHRASE: &'static str = "hey perry";

    pub fn new(enabled: bool, phrase: &str) -> Self {
        Self { enabled, phrase: Self::normalized(phrase) }
    }

    pub fn enabled(enabled: bool) -> Self {
        Self::new(enabled, Self::DEFAULT_PHRASE)
    }

    pub fn match_in_transcript(&self, transcript: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let normalized = Self::normalized(transcript);
        let with_space = format!("{} ", self.phrase);
        if !(crate::text::same(&normalized, &self.phrase) || perry_core::text::has_prefix(&normalized, &with_space)) {
            return None;
        }
        let rest = crate::text::drop_characters(&normalized, crate::text::count(&self.phrase));
        Some(perry_core::text::trim(rest).to_owned())
    }

    pub fn normalized(text: &str) -> String {
        alphanumeric_words(&text.to_lowercase()).collect::<Vec<_>>().join(" ")
    }
}
