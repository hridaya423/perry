//! Swift `String` and `CharacterSet` operations the guide code relies on.

use unicode_segmentation::UnicodeSegmentation;

/// `components(separatedBy: CharacterSet.alphanumerics.inverted)` without the empty pieces.
pub fn alphanumeric_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !perry_core::text::is_alphanumeric(c)).filter(|word| !word.is_empty())
}

/// `dropFirst(count)` on a `String`: drops whole grapheme clusters.
pub fn drop_characters(text: &str, count: usize) -> &str {
    match text.grapheme_indices(true).nth(count) {
        Some((offset, _)) => &text[offset..],
        None => "",
    }
}

/// `dropLast()` on a `String`.
pub fn drop_last_character(text: &str) -> &str {
    match text.grapheme_indices(true).next_back() {
        Some((offset, _)) => &text[..offset],
        None => "",
    }
}

/// `prefix(count)` on a `String`.
pub fn prefix_characters(text: &str, count: usize) -> &str {
    match text.grapheme_indices(true).nth(count) {
        Some((offset, _)) => &text[..offset],
        None => text,
    }
}

/// `trimmingCharacters(in: CharacterSet(charactersIn:))`.
pub fn trim_chars<'a>(text: &'a str, set: &[char]) -> &'a str {
    text.trim_matches(|c: char| set.contains(&c))
}

pub fn count(text: &str) -> usize {
    perry_core::text::character_count(text)
}

/// `hasPrefix`, `hasSuffix` and `==` with canonical equivalence.
pub fn same(a: &str, b: &str) -> bool {
    perry_core::text::canonically_equal(a, b)
}
