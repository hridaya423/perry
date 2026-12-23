use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use perry_platform::names::PersonNameDetector;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

use crate::json_value::JsonValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PersonalDetailKind {
    Secret,
    Email,
    Card,
    Iban,
    Phone,
    Address,
    Person,
}

impl PersonalDetailKind {
    pub const ALL: [PersonalDetailKind; 7] =
        [Self::Secret, Self::Email, Self::Card, Self::Iban, Self::Phone, Self::Address, Self::Person];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Secret => "SECRET",
            Self::Email => "EMAIL",
            Self::Card => "CARD",
            Self::Iban => "IBAN",
            Self::Phone => "PHONE",
            Self::Address => "ADDRESS",
            Self::Person => "PERSON",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalDetail {
    pub kind: PersonalDetailKind,
    /// Byte range in the searched text.
    pub range: Range<usize>,
}

static DETECTOR: LazyLock<RwLock<Arc<dyn PersonNameDetector>>> =
    LazyLock::new(|| RwLock::new(perry_platform::names::default_detector()));

/// Sets the name tagger every [`Redactor`] and [`PersonalDetails::find`] use.
pub fn set_person_name_detector(detector: Arc<dyn PersonNameDetector>) {
    *DETECTOR.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = detector;
}

pub fn person_name_detector() -> Arc<dyn PersonNameDetector> {
    DETECTOR.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

type Accept = fn(&str) -> bool;

static PATTERNS: LazyLock<Vec<(PersonalDetailKind, fancy_regex::Regex, Accept)>> = LazyLock::new(|| {
    let compile = |pattern: &str| fancy_regex::Regex::new(pattern).expect("valid pattern");
    vec![
        (
            PersonalDetailKind::Secret,
            compile(
                r"(?<![A-Za-z0-9])(?:sk-(?:proj-)?[A-Za-z0-9_-]{16,}|sk_[A-Za-z0-9_]{16,}|sk-ant-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,})",
            ),
            (|_| true) as Accept,
        ),
        (PersonalDetailKind::Email, compile(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"), |_| true),
        (PersonalDetailKind::Card, compile(r"(?<![\d])\d(?:[ -]?\d){12,18}(?![\d])"), PersonalDetails::luhn),
        (
            PersonalDetailKind::Iban,
            compile(r"(?<![A-Z0-9])[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?(?![A-Z0-9])"),
            PersonalDetails::iban_checksum,
        ),
        (
            PersonalDetailKind::Phone,
            compile(r"(?<![\w+])\+?(?:\(\d{1,4}\)|\d{1,4})(?:[ .-]?(?:\(\d{1,4}\)|\d{2,5})){2,4}(?![\w])"),
            PersonalDetails::phone_like,
        ),
        (
            PersonalDetailKind::Address,
            compile(
                r"(?<![\d])\d{1,5}[A-Za-z]?\s+(?:[A-Z][a-z]+\s+){1,3}(?:Street|St|Avenue|Ave|Road|Rd|Lane|Ln|Drive|Dr|Boulevard|Blvd|Way|Court|Ct|Place|Pl|Terrace|Close|Crescent|Square)\b",
            ),
            |_| true,
        ),
    ]
});

const COMMAND_VERBS: [&str; 17] = [
    "tell", "ask", "call", "email", "text", "message", "remind", "invite", "ping", "meet", "thank", "add", "send",
    "ring", "show", "write", "reply",
];

/// `Character.wholeNumberValue` for a decimal digit of any script.
fn digit_value(c: char) -> Option<u32> {
    if c.general_category() != GeneralCategory::DecimalNumber {
        return None;
    }
    let mut start = c as u32;
    while let Some(previous) = start.checked_sub(1).and_then(char::from_u32)
        && previous.general_category() == GeneralCategory::DecimalNumber
    {
        start -= 1;
    }
    Some((c as u32 - start) % 10)
}

fn is_number(c: char) -> bool {
    matches!(
        c.general_category(),
        GeneralCategory::DecimalNumber | GeneralCategory::LetterNumber | GeneralCategory::OtherNumber
    )
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

pub struct PersonalDetails;

impl PersonalDetails {
    pub const NOTE: &'static str = "Some personal details in this conversation are replaced by placeholders such as ⟨PERSON_1⟩ or ⟨EMAIL_1⟩. Use each placeholder exactly as written, including in tool arguments. Never guess the real value.";

    pub fn find(text: &str, known_names: &[String]) -> Vec<PersonalDetail> {
        Self::find_with(text, known_names, person_name_detector().as_ref())
    }

    pub fn find_with(text: &str, known_names: &[String], detector: &dyn PersonNameDetector) -> Vec<PersonalDetail> {
        let mut found: Vec<PersonalDetail> = Vec::new();
        let mut add = |kind: PersonalDetailKind, range: Range<usize>| {
            if !found.iter().any(|detail| overlaps(&detail.range, &range)) {
                found.push(PersonalDetail { kind, range });
            }
        };
        for (kind, pattern, accepts) in PATTERNS.iter() {
            for found_match in pattern.find_iter(text).flatten() {
                if accepts(found_match.as_str()) {
                    add(*kind, found_match.range());
                }
            }
        }
        for name in known_names.iter().filter(|name| name.graphemes(true).count() > 1) {
            let pattern = format!(r"(?i)(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])", regex::escape(name));
            if let Ok(regex) = fancy_regex::Regex::new(&pattern) {
                for found_match in regex.find_iter(text).flatten() {
                    add(PersonalDetailKind::Person, found_match.range());
                }
            }
        }
        for range in Self::person_names(text, detector) {
            add(PersonalDetailKind::Person, range);
        }
        found.sort_by_key(|detail| detail.range.start);
        found
    }

    fn person_names(text: &str, detector: &dyn PersonNameDetector) -> Vec<Range<usize>> {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for range in detector.personal_name_words(text) {
            if text[range.clone()].contains('⟨') {
                continue;
            }
            match ranges.last_mut() {
                Some(last) if last.end <= range.start && &text[last.end..range.start] == " " => last.end = range.end,
                _ => ranges.push(range),
            }
        }
        ranges.into_iter().filter_map(|range| Self::without_leading_command(range, text)).collect()
    }

    fn without_leading_command(range: Range<usize>, text: &str) -> Option<Range<usize>> {
        let before = text[..range.start].chars().rev().find(|c| !c.is_whitespace());
        if before.is_some_and(|c| !".!?:".contains(c)) {
            return Some(range);
        }
        let Some(space) = text[range.clone()].find(' ').map(|offset| range.start + offset) else { return Some(range) };
        if !COMMAND_VERBS.contains(&text[range.start..space].to_lowercase().as_str()) {
            return Some(range);
        }
        let rest = space + 1..range.end;
        (!rest.is_empty()).then_some(rest)
    }

    pub fn luhn(candidate: &str) -> bool {
        let digits: Vec<u32> = candidate.chars().filter_map(digit_value).collect();
        if !(13..=19).contains(&digits.len()) {
            return false;
        }
        let sum: u32 = digits
            .iter()
            .rev()
            .enumerate()
            .map(|(offset, digit)| {
                if offset % 2 == 1 {
                    let doubled = digit * 2;
                    if doubled > 9 { doubled - 9 } else { doubled }
                } else {
                    *digit
                }
            })
            .sum();
        sum.is_multiple_of(10)
    }

    pub fn iban_checksum(candidate: &str) -> bool {
        let compact: Vec<char> = candidate.chars().filter(|c| !c.is_whitespace()).collect();
        if !(15..=34).contains(&compact.len()) {
            return false;
        }
        let rearranged = compact[4..].iter().chain(compact[..4].iter());
        let mut remainder: u64 = 0;
        for character in rearranged {
            let value = match digit_value(*character) {
                Some(value) => value as i64,
                None if character.is_ascii() => *character as i64 - 55,
                None => return false,
            };
            for digit in value.to_string().chars() {
                let Some(digit) = digit.to_digit(10) else { continue };
                remainder = (remainder * 10 + digit as u64) % 97;
            }
        }
        remainder == 1
    }

    pub fn phone_like(candidate: &str) -> bool {
        let digits = candidate.chars().filter(|c| is_number(*c)).count();
        if !(9..=15).contains(&digits) {
            return false;
        }
        if candidate.starts_with('+') || candidate.chars().any(|c| ".-()".contains(c)) {
            return true;
        }
        (2..=3).contains(&candidate.split(' ').filter(|part| !part.is_empty()).count())
    }
}

#[derive(Default)]
struct Vault {
    placeholders: HashMap<String, String>,
    person_order: Vec<String>,
    originals: Vec<(String, String)>,
    counts: HashMap<PersonalDetailKind, usize>,
}

/// `Redactor`: swaps personal details for stable placeholders and back.
pub struct Redactor {
    known_names: Vec<String>,
    detector: Option<Arc<dyn PersonNameDetector>>,
    vault: Mutex<Vault>,
}

impl Redactor {
    pub fn new(known_names: Vec<String>) -> Self {
        Self { known_names, detector: None, vault: Mutex::new(Vault::default()) }
    }

    pub fn with_detector(known_names: Vec<String>, detector: Arc<dyn PersonNameDetector>) -> Self {
        Self { known_names, detector: Some(detector), vault: Mutex::new(Vault::default()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vault> {
        self.vault.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn hidden_count(&self) -> usize {
        self.lock().originals.len()
    }

    pub fn redact(&self, text: &str) -> String {
        let seen: Vec<String> = {
            let vault = self.lock();
            vault
                .person_order
                .iter()
                .filter_map(|key| vault.placeholders.get(key))
                .filter_map(|token| {
                    vault
                        .originals
                        .iter()
                        .find(|(candidate, _)| candidate == token)
                        .map(|(_, original)| original.clone())
                })
                .collect()
        };
        let names: Vec<String> = seen.into_iter().chain(self.known_names.iter().cloned()).collect();
        let details = match &self.detector {
            Some(detector) => PersonalDetails::find_with(text, &names, detector.as_ref()),
            None => PersonalDetails::find(text, &names),
        };
        if details.is_empty() {
            return text.to_owned();
        }
        let mut vault = self.lock();
        let mut result = text.to_owned();
        for detail in details.iter().rev() {
            let original = &text[detail.range.clone()];
            let token = Self::placeholder(&mut vault, original, detail.kind);
            result.replace_range(detail.range.clone(), &token);
        }
        result
    }

    pub fn restore(&self, text: &str) -> String {
        if !text.contains('⟨') {
            return text.to_owned();
        }
        let vault = self.lock();
        vault.originals.iter().fold(text.to_owned(), |text, (token, original)| text.replace(token.as_str(), original))
    }

    pub fn redact_value(&self, value: &JsonValue) -> JsonValue {
        value.map_strings(&|text| self.redact(text))
    }

    pub fn restore_value(&self, value: &JsonValue) -> JsonValue {
        value.map_strings(&|text| self.restore(text))
    }

    fn placeholder(vault: &mut Vault, original: &str, kind: PersonalDetailKind) -> String {
        let key = format!("{}:{}", kind.raw_value(), original.to_lowercase());
        if let Some(existing) = vault.placeholders.get(&key) {
            return existing.clone();
        }
        let number = vault.counts.get(&kind).copied().unwrap_or(0) + 1;
        vault.counts.insert(kind, number);
        let token = format!("⟨{}_{number}⟩", kind.raw_value());
        if kind == PersonalDetailKind::Person {
            vault.person_order.push(key.clone());
        }
        vault.placeholders.insert(key, token.clone());
        vault.originals.push((token.clone(), original.to_owned()));
        token
    }
}

/// `RestoringText`: restores placeholders in streamed text, holding back a placeholder until it is whole.
pub struct RestoringText {
    redactor: Arc<Redactor>,
    pending: String,
}

impl RestoringText {
    pub fn new(redactor: Arc<Redactor>) -> Self {
        Self { redactor, pending: String::new() }
    }

    pub fn feed(&mut self, chunk: &str) -> String {
        self.pending += chunk;
        if let Some(open) = self.pending.rfind('⟨')
            && !self.pending[open..].contains('⟩')
            && self.pending[open..].graphemes(true).count() < 24
        {
            let ready = self.redactor.restore(&self.pending[..open]);
            self.pending = self.pending[open..].to_owned();
            return ready;
        }
        self.flush()
    }

    pub fn flush(&mut self) -> String {
        let pending = std::mem::take(&mut self.pending);
        self.redactor.restore(&pending)
    }
}
