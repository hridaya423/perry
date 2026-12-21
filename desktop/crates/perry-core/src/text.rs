//! Foundation string semantics the Swift code relies on.

use std::cmp::Ordering;

use caseless::Caseless;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trim(text: &str) -> &str {
    text.trim_matches(char::is_whitespace)
}

/// `CharacterSet.alphanumerics`: general categories L, M and N.
pub fn is_alphanumeric(c: char) -> bool {
    matches!(
        c.general_category_group(),
        GeneralCategoryGroup::Letter | GeneralCategoryGroup::Mark | GeneralCategoryGroup::Number
    )
}

/// `CharacterSet.punctuationCharacters`: general category P.
pub fn is_punctuation(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Punctuation
}

/// `String.hasPrefix`, which compares whole grapheme clusters.
pub fn has_prefix(text: &str, prefix: &str) -> bool {
    text.starts_with(prefix) && grapheme_boundary(text, prefix.len())
}

/// `String.hasSuffix`, which compares whole grapheme clusters.
pub fn has_suffix(text: &str, suffix: &str) -> bool {
    text.ends_with(suffix) && grapheme_boundary(text, text.len() - suffix.len())
}

fn grapheme_boundary(text: &str, offset: usize) -> bool {
    offset == 0
        || offset == text.len()
        || unicode_segmentation::GraphemeCursor::new(offset, text.len(), true).is_boundary(text, 0).unwrap_or(false)
}

/// Foundation's `StringProtocol.contains(_:)`: canonical equivalence, and an empty needle never matches.
pub fn contains(haystack: &str, needle: &str) -> bool {
    !needle.is_empty() && haystack.nfc().collect::<String>().contains(&needle.nfc().collect::<String>())
}

/// `==` on Swift strings, which compares canonical equivalents as equal.
pub fn canonically_equal(a: &str, b: &str) -> bool {
    a == b || a.nfc().eq(b.nfc())
}

/// Swift's `String.count`: grapheme clusters.
pub fn character_count(text: &str) -> usize {
    text.graphemes(true).count()
}

fn fold_into(c: char, out: &mut String) {
    out.extend(std::iter::once(c).nfd().filter(|d| !is_combining_mark(*d)).default_case_fold());
}

/// `replacingOccurrences(of:with:options: [.caseInsensitive, .diacriticInsensitive])`.
pub fn replace_insensitive(haystack: &str, target: &str, replacement: &str) -> String {
    let mut needle = String::new();
    for c in target.chars() {
        fold_into(c, &mut needle);
    }
    if needle.is_empty() {
        return haystack.to_owned();
    }
    let mut folded = String::new();
    let mut units: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (start, c) in haystack.char_indices() {
        let fold_start = folded.len();
        fold_into(c, &mut folded);
        units.push((start, start + c.len_utf8(), fold_start, folded.len()));
    }
    let mut result = String::with_capacity(haystack.len());
    let mut copied = 0;
    let mut index = 0;
    while index < units.len() {
        let (start, _, fold_start, fold_end) = units[index];
        if fold_start == fold_end || !folded[fold_start..].starts_with(&needle) {
            index += 1;
            continue;
        }
        let match_end = fold_start + needle.len();
        let Some(mut last) = (index..units.len()).find(|&unit| units[unit].3 == match_end) else {
            index += 1;
            continue;
        };
        while last + 1 < units.len() && units[last + 1].2 == units[last + 1].3 {
            last += 1;
        }
        result.push_str(&haystack[copied..start]);
        result.push_str(replacement);
        copied = units[last].1;
        index = last + 1;
    }
    result.push_str(&haystack[copied..]);
    result
}

const ASCII_COLLATION: &str = "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789";

fn primary_weight(c: char) -> (u8, u32) {
    if let Some(position) = ASCII_COLLATION.find(c) {
        return (0, position as u32);
    }
    match c.general_category_group() {
        GeneralCategoryGroup::Separator | GeneralCategoryGroup::Other => (1, c as u32),
        GeneralCategoryGroup::Punctuation => (2, c as u32),
        GeneralCategoryGroup::Symbol => (3, c as u32),
        GeneralCategoryGroup::Number => (4, c as u32),
        _ => (5, c as u32),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct CollationLevels {
    primary: Vec<(u8, u32)>,
    secondary: Vec<Vec<char>>,
    tertiary: Vec<bool>,
}

fn collation_levels(text: &str) -> CollationLevels {
    let mut levels = CollationLevels { primary: Vec::new(), secondary: Vec::new(), tertiary: Vec::new() };
    for c in text.nfd() {
        if is_combining_mark(c) {
            if let Some(marks) = levels.secondary.last_mut() {
                marks.push(c);
            }
            continue;
        }
        levels.tertiary.push(c.is_uppercase());
        levels.secondary.push(Vec::new());
        levels.primary.extend(std::iter::once(c).default_case_fold().map(primary_weight));
    }
    levels
}

/// `localizedCaseInsensitiveCompare` approximated without ICU: base letters, then accents, then lowercase first.
pub fn localized_case_insensitive_compare(a: &str, b: &str) -> Ordering {
    collation_levels(a).cmp(&collation_levels(b)).then_with(|| a.cmp(b))
}
