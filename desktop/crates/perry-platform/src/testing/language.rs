use std::collections::BTreeMap;

use crate::language::LanguageDetector;

/// Answers from a fixed table of whole texts.
#[derive(Debug, Default)]
pub struct TableLanguageDetector {
    pub table: BTreeMap<String, String>,
}

impl LanguageDetector for TableLanguageDetector {
    fn detect(&self, text: &str) -> Option<String> {
        self.table.get(text).cloned()
    }
}
