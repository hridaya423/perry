//! Swift `Regex` literals test `\b` against Unicode default word boundaries (UAX #29), where `2.0.1`
//! or `file.txt` is one word. The `regex` crate's `\b` breaks at every `.`, so patterns whose `\b`
//! sits at their ends go through [`UnicodeRegex`] instead.

use std::collections::BTreeSet;

use regex::{Captures, Regex};
use unicode_segmentation::UnicodeSegmentation;

struct Alternative {
    body: Regex,
    whole: Regex,
    start_boundary: bool,
    end_boundary: bool,
}

/// One alternation of patterns, each with optional `\b` at its start and end, tried in order at each position.
pub struct UnicodeRegex {
    alternatives: Vec<Alternative>,
}

fn boundaries(text: &str) -> BTreeSet<usize> {
    let mut set: BTreeSet<usize> = text.split_word_bound_indices().map(|(offset, _)| offset).collect();
    set.insert(text.len());
    set
}

impl UnicodeRegex {
    /// Each entry is `(body, \b before, \b after)`; `body` must not contain `\b` itself.
    pub fn new(alternatives: &[(&str, bool, bool)]) -> Self {
        Self {
            alternatives: alternatives
                .iter()
                .map(|(body, start_boundary, end_boundary)| Alternative {
                    body: Regex::new(&format!("^(?:{body})")).expect("valid pattern"),
                    whole: Regex::new(&format!("^(?:{body})$")).expect("valid pattern"),
                    start_boundary: *start_boundary,
                    end_boundary: *end_boundary,
                })
                .collect(),
        }
    }

    fn match_at<'t>(&self, text: &'t str, start: usize, bounds: &BTreeSet<usize>) -> Option<(usize, Captures<'t>)> {
        let rest = &text[start..];
        for alternative in &self.alternatives {
            if alternative.start_boundary && !bounds.contains(&start) {
                continue;
            }
            if !alternative.body.is_match(rest) {
                continue;
            }
            if !alternative.end_boundary {
                let captures = alternative.body.captures(rest)?;
                let end = start + captures.get(0)?.end();
                return Some((end, captures));
            }
            for &end in bounds.range(start + 1..).rev() {
                if let Some(captures) = alternative.whole.captures(&text[start..end]) {
                    return Some((end, captures));
                }
            }
        }
        None
    }

    pub fn is_match(&self, text: &str) -> bool {
        let bounds = boundaries(text);
        text.char_indices().map(|(offset, _)| offset).any(|start| self.match_at(text, start, &bounds).is_some())
    }

    /// `String.replacing(_:with:)`: every non-overlapping match, leftmost first; capture offsets are relative to the match.
    pub fn replace(&self, text: &str, mut replacement: impl FnMut(&Captures) -> String) -> String {
        let bounds = boundaries(text);
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        let mut start = 0;
        while start < text.len() {
            if let Some((end, captures)) = self.match_at(text, start, &bounds)
                && end > start
            {
                out += &text[copied..start];
                out += &replacement(&captures);
                copied = end;
                start = end;
                continue;
            }
            start += text[start..].chars().next().map_or(1, char::len_utf8);
        }
        out += &text[copied..];
        out
    }
}

#[cfg(test)]
mod tests {
    use super::UnicodeRegex;

    #[test]
    fn dotted_version_numbers_are_one_word() {
        let number = UnicodeRegex::new(&[(r"\d{1,3}(?:,\d{3})+", true, true), (r"\d+(?:\.\d+)?", true, true)]);
        assert_eq!(
            number.replace("Version 2.0.1 of 3.14 and 1,000.", |c| format!("<{}>", &c[0])),
            "Version 2.0.1 of <3.14> and <1,000>."
        );
        assert!(!number.is_match("file2.0.1"));
    }
}
