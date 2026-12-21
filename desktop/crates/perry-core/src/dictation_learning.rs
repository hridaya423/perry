use std::collections::HashMap;

use crate::{Date, text};

fn is_separator(c: char) -> bool {
    !text::is_alphanumeric(c) && c != '\'' && c != '’'
}

fn split_tokens(text: &str) -> Vec<String> {
    text.split(is_separator)
        .map(|token| token.trim_matches(['\'', '’']))
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Lower-cased words, split on everything but letters, marks, digits and apostrophes.
pub fn tokens(text: &str) -> Vec<String> {
    split_tokens(&text.to_lowercase())
}

pub fn case_sensitive_tokens(text: &str) -> Vec<String> {
    split_tokens(text)
}

pub const LEARN_WINDOW: f64 = 20.0;

/// Word substitutions the user made to dictated text within the learn window.
pub fn learn(inserted: &str, observed: &str, inserted_at: Date, observed_at: Date) -> HashMap<String, String> {
    if observed_at.seconds_since(inserted_at) > LEARN_WINDOW || observed_at < inserted_at {
        return HashMap::new();
    }
    let inserted_tokens = tokens(inserted);
    let observed_tokens = tokens(observed);
    if inserted_tokens.len() != observed_tokens.len() {
        return HashMap::new();
    }
    let observed_cased = case_sensitive_tokens(observed);
    let mut learned: HashMap<String, String> = HashMap::new();
    for (index, (from, to)) in inserted_tokens.iter().zip(&observed_tokens).enumerate() {
        if text::canonically_equal(from, to) {
            continue;
        }
        let key =
            learned.keys().find(|key| text::canonically_equal(key, from)).cloned().unwrap_or_else(|| from.clone());
        learned.insert(key, observed_cased[index].clone());
    }
    learned
}
