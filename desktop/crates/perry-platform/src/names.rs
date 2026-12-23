//! Person-name detection, in place of `NLTagger` with the `.nameType` scheme.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

/// Finds words that name a person.
pub trait PersonNameDetector: Send + Sync {
    /// Byte ranges of the words tagged `.personalName`, in text order, one range per word.
    fn personal_name_words(&self, text: &str) -> Vec<Range<usize>>;
}

mod ner;

pub use ner::{CombinedNameDetector, NerNameDetector};

/// The detector a platform ships with. macOS uses `NLTagger` from Swift; Windows and Linux have
/// no system name tagger, so this is [`CombinedNameDetector`] once the name model is installed
/// under [`crate::models::models_root`], and [`ListedNameDetector`] until then.
pub fn default_detector() -> std::sync::Arc<dyn PersonNameDetector> {
    match crate::models::models_root().map(|root| NerNameDetector::load(&root)) {
        Some(Ok(model)) => std::sync::Arc::new(CombinedNameDetector { model }),
        _ => std::sync::Arc::new(ListedNameDetector),
    }
}

/// Finds no names: the Swift fallback when no tagger exists.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNameDetector;

impl PersonNameDetector for NoNameDetector {
    fn personal_name_words(&self, _text: &str) -> Vec<Range<usize>> {
        Vec::new()
    }
}

/// Finds names from bundled lists, without a statistical model.
///
/// Given names come from the 1990 US Census first-name lists (public domain) and Wikidata's
/// male and female given-name items with an English label (CC0); surnames from the 1990 US Census
/// surname list, its 10,000 most common entries. A capitalized given name is a name unless it
/// follows an article (the Hilton), or is also a common English word (May, Will, Grace) without a
/// surname after it. A capitalized surname or unknown word right after a name joins the name. A
/// title such as Dr or Ms is tagged together with the capitalized word after it. A surname alone is
/// not a name, since many are ordinary words and brands (Brown, Ford, Apple). Names on neither list
/// are missed: unlike `NLTagger`, nothing here guesses from context.
#[derive(Debug, Default, Clone, Copy)]
pub struct ListedNameDetector;

static GIVEN: LazyLock<HashSet<&'static str>> = LazyLock::new(|| include_str!("names/given.txt").lines().collect());
static SURNAMES: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| include_str!("names/surnames.txt").lines().collect());
static COMMON: LazyLock<HashSet<&'static str>> = LazyLock::new(|| include_str!("names/common.txt").lines().collect());

const TITLES: [&str; 9] = ["mr", "mrs", "ms", "miss", "dr", "prof", "sir", "dame", "mx"];
const ARTICLES: [&str; 3] = ["the", "a", "an"];

#[derive(Debug, Clone)]
struct Word {
    range: Range<usize>,
    key: String,
    capitalized: bool,
    opens_sentence: bool,
    joined_to_previous: bool,
}

fn words(text: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut start: Option<usize> = None;
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let mut index = 0;
    while index <= characters.len() {
        let (offset, c) = characters.get(index).copied().unwrap_or((text.len(), ' '));
        let inner_mark = matches!(c, '\'' | '’' | '-')
            && start.is_some()
            && characters.get(index + 1).is_some_and(|(_, next)| next.is_alphabetic());
        if c.is_alphabetic() || inner_mark {
            start.get_or_insert(offset);
        } else if let Some(begin) = start.take() {
            let mut end = offset;
            for suffix in ["'s", "’s"] {
                if text[begin..end].len() > suffix.len() + 1 && text[begin..end].ends_with(suffix) {
                    end -= suffix.len();
                }
            }
            let word = &text[begin..end];
            let mut letters = word.chars();
            let capitalized = letters.next().is_some_and(char::is_uppercase) && word.chars().any(char::is_lowercase);
            let before = text[..begin].trim_end_matches([' ', '\t']);
            let opens_sentence = match before.chars().next_back() {
                None => true,
                Some(previous) => ".!?:;\n\r\"“”([{—".contains(previous),
            };
            let joined_to_previous = words
                .last()
                .is_some_and(|last| &text[last.range.end..begin] == " " || &text[last.range.end..begin] == ". ");
            words.push(Word {
                range: begin..end,
                key: word.to_lowercase(),
                capitalized,
                opens_sentence,
                joined_to_previous,
            });
        }
        index += 1;
    }
    words
}

fn is_given(word: &Word) -> bool {
    word.capitalized && word.key.chars().count() >= 2 && GIVEN.contains(word.key.as_str())
}

fn is_plain_given(word: &Word) -> bool {
    is_given(word) && word.key.chars().count() >= 3 && !COMMON.contains(word.key.as_str())
}

fn can_extend(word: &Word) -> bool {
    word.capitalized
        && word.joined_to_previous
        && !word.opens_sentence
        && (SURNAMES.contains(word.key.as_str())
            || GIVEN.contains(word.key.as_str())
            || !COMMON.contains(word.key.as_str()))
}

impl PersonNameDetector for ListedNameDetector {
    fn personal_name_words(&self, text: &str) -> Vec<Range<usize>> {
        let words = words(text);
        let mut tagged = vec![false; words.len()];
        let mut index = 0;
        while index < words.len() {
            let word = &words[index];
            let after_title = index > 0
                && TITLES.contains(&words[index - 1].key.as_str())
                && words[index - 1].capitalized
                && word.capitalized
                && word.joined_to_previous;
            let next_is_surname = words.get(index + 1).is_some_and(|next| {
                next.capitalized
                    && next.joined_to_previous
                    && !next.opens_sentence
                    && SURNAMES.contains(next.key.as_str())
            });
            let after_article =
                index > 0 && ARTICLES.contains(&words[index - 1].key.as_str()) && word.joined_to_previous;
            let starts_name = after_title
                || (!after_article && is_plain_given(word))
                || (!after_article && is_given(word) && !word.opens_sentence && next_is_surname);
            if !starts_name {
                index += 1;
                continue;
            }
            if after_title {
                tagged[index - 1] = true;
            }
            tagged[index] = true;
            let mut next = index + 1;
            while next < words.len() && next - index <= 3 && can_extend(&words[next]) {
                tagged[next] = true;
                next += 1;
            }
            index = next;
        }
        words
            .into_iter()
            .zip(tagged)
            .filter(|(_, tagged)| *tagged)
            .map(|(word, _)| {
                let with_dot = TITLES.contains(&word.key.as_str()) && text[word.range.end..].starts_with('.');
                word.range.start..word.range.end + usize::from(with_dot)
            })
            .collect()
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    use std::ops::Range;

    use super::PersonNameDetector;

    /// Tags every word that equals one of the listed names. For tests of the redaction mechanics.
    #[derive(Debug, Default, Clone)]
    pub struct ListedNames {
        names: Vec<String>,
    }

    impl ListedNames {
        pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(names: I) -> Self {
            Self { names: names.into_iter().map(Into::into).collect() }
        }
    }

    impl PersonNameDetector for ListedNames {
        fn personal_name_words(&self, text: &str) -> Vec<Range<usize>> {
            let mut words = Vec::new();
            let mut start = None;
            for (index, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
                let part = c.is_alphanumeric() || c == '\'';
                match (start, part) {
                    (None, true) => start = Some(index),
                    (Some(begin), false) => {
                        if self.names.iter().any(|name| name == &text[begin..index]) {
                            words.push(begin..index);
                        }
                        start = None;
                    }
                    _ => {}
                }
            }
            words
        }
    }
}
