use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::geometry::{CgPoint, CgRect, CgVector};

#[derive(Debug, Clone, PartialEq)]
pub struct SpokenWord {
    pub text: String,
    pub start: f64,
    pub duration: f64,
}

impl SpokenWord {
    pub fn new(text: impl Into<String>, start: f64, duration: f64) -> Self {
        Self { text: text.into(), start, duration }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraceSample {
    pub t: f64,
    pub point: CgPoint,
    pub window_id: Option<i64>,
    pub over_perry: bool,
}

impl TraceSample {
    pub fn new(t: f64, point: CgPoint, window_id: Option<i64>, over_perry: bool) -> Self {
        Self { t, point, window_id, over_perry }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObservedElement {
    pub id: String,
    pub role: String,
    pub label: String,
    pub frame: CgRect,
    pub window_id: i64,
    pub value: Option<String>,
}

impl ObservedElement {
    pub fn new(
        id: impl Into<String>,
        role: impl Into<String>,
        label: impl Into<String>,
        frame: CgRect,
        window_id: i64,
    ) -> Self {
        Self { id: id.into(), role: role.into(), label: label.into(), frame, window_id, value: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeixisBinding {
    pub word: String,
    pub time: f64,
    pub point: CgPoint,
    pub window_id: Option<i64>,
    pub element: Option<ObservedElement>,
    pub is_window_level: bool,
}

static LEXICON: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "this",
        "that",
        "here",
        "there",
        "these",
        "those",
        "it",
        "esto",
        "este",
        "esta",
        "eso",
        "ese",
        "esa",
        "aquí",
        "ahí",
        "allí",
        "ceci",
        "cela",
        "ça",
        "ici",
        "là",
        "ce",
        "cette",
        "das",
        "dies",
        "dieser",
        "diese",
        "dieses",
        "hier",
        "dort",
        "da",
        "yah",
        "ye",
        "yahan",
        "vahan",
        "wo",
        "यह",
        "ये",
        "यहाँ",
        "यहां",
        "वहाँ",
        "वहां",
        "वो",
        "これ",
        "それ",
        "あれ",
        "ここ",
        "そこ",
        "あそこ",
        "这",
        "这个",
        "那",
        "那个",
        "这里",
        "那里",
    ]
    .into_iter()
    .collect()
});

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

fn normalize(word: &str) -> String {
    word.to_lowercase().trim_matches(|c: char| c.is_whitespace() || perry_core::text::is_punctuation(c)).to_owned()
}

pub struct DeixisResolver;

impl DeixisResolver {
    pub const POINTER_LEAD: f64 = 0.25;
    pub const STILL_THRESHOLD: f64 = 4.0;

    pub fn is_demonstrative(word: &str) -> bool {
        let normalized = normalize(word);
        if LEXICON.contains(normalized.as_str()) {
            return true;
        }
        if !normalized.chars().any(is_cjk) {
            return false;
        }
        LEXICON
            .iter()
            .filter(|entry| entry.chars().any(is_cjk))
            .any(|entry| perry_core::text::has_prefix(&normalized, entry))
    }

    pub fn resolve(
        words: &[SpokenWord],
        trace: &[TraceSample],
        elements: &[ObservedElement],
        window_offsets: &HashMap<i64, CgVector>,
    ) -> Vec<DeixisBinding> {
        let eligible: Vec<&TraceSample> = trace.iter().filter(|sample| !sample.over_perry).collect();
        let first = eligible.first().copied();
        let origin = first.map_or(CgPoint::ZERO, |first| first.point);
        let max_distance = eligible.iter().fold(0.0f64, |distance, sample| {
            distance.max((sample.point.x - origin.x).hypot(sample.point.y - origin.y))
        });
        let window_level = eligible.is_empty() || max_distance < Self::STILL_THRESHOLD;
        words
            .iter()
            .filter(|word| Self::is_demonstrative(&word.text))
            .map(|word| {
                if window_level {
                    let element = first.and_then(|first| Self::hit_test(first, elements, window_offsets));
                    return DeixisBinding {
                        word: word.text.clone(),
                        time: word.start,
                        point: first.map_or(CgPoint::ZERO, |first| first.point),
                        window_id: first.and_then(|first| first.window_id),
                        is_window_level: element.is_none(),
                        element,
                    };
                }
                let sample = Self::nearest_sample(word, &eligible);
                DeixisBinding {
                    word: word.text.clone(),
                    time: word.start,
                    point: sample.map_or(CgPoint::ZERO, |sample| sample.point),
                    window_id: sample.and_then(|sample| sample.window_id),
                    element: sample.and_then(|sample| Self::hit_test(sample, elements, window_offsets)),
                    is_window_level: false,
                }
            })
            .collect()
    }

    fn nearest_sample<'a>(word: &SpokenWord, eligible: &[&'a TraceSample]) -> Option<&'a TraceSample> {
        let lower = word.start - Self::POINTER_LEAD;
        let upper = word.start + word.duration;
        let mut in_window: Option<&TraceSample> = None;
        for sample in eligible.iter().filter(|sample| sample.t >= lower && sample.t <= upper) {
            if in_window.is_none_or(|best| (sample.t - word.start).abs() < (best.t - word.start).abs()) {
                in_window = Some(sample);
            }
        }
        in_window
            .or_else(|| eligible.iter().rev().find(|sample| sample.t < lower).copied())
            .or_else(|| eligible.first().copied())
    }

    fn hit_test(
        sample: &TraceSample,
        elements: &[ObservedElement],
        window_offsets: &HashMap<i64, CgVector>,
    ) -> Option<ObservedElement> {
        let mut point = sample.point;
        if let Some(offset) = sample.window_id.and_then(|id| window_offsets.get(&id)) {
            point = CgPoint::new(point.x - offset.dx, point.y - offset.dy);
        }
        let mut best: Option<&ObservedElement> = None;
        for element in elements.iter().filter(|element| {
            element.frame.contains(point) && sample.window_id.is_none_or(|id| element.window_id == id)
        }) {
            let area = element.frame.width() * element.frame.height();
            if best.is_none_or(|best| area < best.frame.width() * best.frame.height()) {
                best = Some(element);
            }
        }
        best.cloned()
    }

    pub fn context_lines(bindings: &[DeixisBinding]) -> Vec<String> {
        bindings
            .iter()
            .enumerate()
            .map(|(index, binding)| {
                let n = index + 1;
                if let Some(element) = &binding.element {
                    return format!(
                        "({n}) \"{}\" → {} \"{}\" in window {}",
                        binding.word, element.role, element.label, element.window_id
                    );
                }
                if binding.is_window_level {
                    return match binding.window_id {
                        Some(window) => format!("({n}) \"{}\" → the whole window {window}", binding.word),
                        None => format!("({n}) \"{}\" → the whole screen", binding.word),
                    };
                }
                let mut line = format!(
                    "({n}) \"{}\" → point ({}, {})",
                    binding.word,
                    binding.point.x.trunc() as i64,
                    binding.point.y.trunc() as i64
                );
                if let Some(window) = binding.window_id {
                    line += &format!(" in window {window}");
                }
                line
            })
            .collect()
    }
}
