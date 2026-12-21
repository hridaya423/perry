use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::error::BrainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PronunciationSource {
    User,
    Learned,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Pronunciation {
    pub written: String,
    pub spoken: String,
    pub source: PronunciationSource,
}

impl Pronunciation {
    pub fn new(written: &str, spoken: &str, source: PronunciationSource) -> Self {
        Self {
            written: perry_core::text::trim(written).to_owned(),
            spoken: perry_core::text::trim(spoken).to_owned(),
            source,
        }
    }

    pub fn id(&self) -> String {
        self.written.to_lowercase()
    }
}

/// `PronunciationStore`: the user's respellings, in `pronunciations.json`.
#[derive(Debug, Clone)]
pub struct PronunciationStore {
    file: Option<PathBuf>,
}

impl PronunciationStore {
    pub fn new(directory: Option<&Path>) -> Self {
        Self { file: directory.map(|directory| directory.join("pronunciations.json")) }
    }

    pub fn entries(&self) -> Vec<Pronunciation> {
        let Some(data) = self.file.as_ref().and_then(|file| std::fs::read(file).ok()) else { return Vec::new() };
        serde_json::from_slice(&data).unwrap_or_default()
    }

    pub fn set(&self, entry: Pronunciation) -> Result<(), BrainError> {
        if entry.written.is_empty() || entry.spoken.is_empty() {
            return Ok(());
        }
        let mut all: Vec<Pronunciation> =
            self.entries().into_iter().filter(|existing| existing.id() != entry.id()).collect();
        all.push(entry);
        all.sort_by(|a, b| perry_core::text::localized_case_insensitive_compare(&a.written, &b.written));
        self.save(&all)
    }

    pub fn remove(&self, written: &str) -> Result<(), BrainError> {
        let lowered = written.to_lowercase();
        self.save(&self.entries().into_iter().filter(|entry| entry.id() != lowered).collect::<Vec<_>>())
    }

    fn save(&self, entries: &[Pronunciation]) -> Result<(), BrainError> {
        let Some(file) = &self.file else { return Ok(()) };
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = perry_core::json::encode(entries, perry_core::json::Format::PRETTY_SORTED)
            .map_err(|error| BrainError::other(error.to_string()))?;
        crate::fs_util::write_atomic(file, &data)?;
        Ok(())
    }

    /// Replaces each written form, as a whole word in any case, with its spoken form. Longest first.
    pub fn respell(text: &str, entries: &[Pronunciation]) -> String {
        let mut sorted: Vec<&Pronunciation> = entries.iter().collect();
        sorted.sort_by_key(|entry| std::cmp::Reverse(entry.written.graphemes(true).count()));
        sorted.into_iter().fold(text.to_owned(), |text, entry| {
            let pattern = format!(r"(?i)(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])", regex::escape(&entry.written));
            match fancy_regex::Regex::new(&pattern) {
                Ok(regex) => regex.replace_all(&text, fancy_regex::NoExpand(&entry.spoken)).into_owned(),
                Err(_) => text,
            }
        })
    }
}
