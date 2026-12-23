use std::collections::HashSet;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FactKind {
    Profile,
    Preference,
    Person,
    Project,
    Event,
}

/// `Int?` as `JSONDecoder` reads it: whole numbers, including ones written with a fraction of zero.
fn optional_int<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let Some(number) = Option::<serde_json::Number>::deserialize(deserializer)? else { return Ok(None) };
    if let Some(value) = number.as_i64() {
        return Ok(Some(value));
    }
    match number.as_f64() {
        Some(value) if value.fract() == 0.0 && value >= i64::MIN as f64 && value < i64::MAX as f64 => {
            Ok(Some(value as i64))
        }
        _ => Err(serde::de::Error::custom("Parsed JSON number does not fit in Int.")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedFact {
    pub text: String,
    pub kind: FactKind,
    pub subject: String,
    #[serde(default, deserialize_with = "optional_int", skip_serializing_if = "Option::is_none")]
    pub days: Option<i64>,
}

impl LearnedFact {
    pub fn new(text: impl Into<String>, kind: FactKind, subject: impl Into<String>, days: Option<i64>) -> Self {
        Self { text: text.into(), kind, subject: subject.into(), days }
    }
}

#[derive(Deserialize)]
struct Reply {
    facts: Vec<LearnedFact>,
}

fn prefix(text: &str, count: usize) -> String {
    text.graphemes(true).take(count).collect()
}

/// `text[firstIndex(of: "{")...lastIndex(of: "}")]`. Swift traps when the last `}` comes before the first `{`;
/// that reads as no reply here.
fn object_span(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end >= start).then(|| &text[start..=end])
}

fn decode_reply(text: &str) -> Option<Reply> {
    serde_json::from_str(object_span(text)?).ok()
}

static SECRET_KEY: LazyLock<crate::unicode_regex::UnicodeRegex> =
    LazyLock::new(|| crate::unicode_regex::UnicodeRegex::new(&[(r"(?:sk|pk|rk)[-_][A-Za-z0-9_\-]{12,}", true, false)]));
static CARD_NUMBER: LazyLock<crate::unicode_regex::UnicodeRegex> =
    LazyLock::new(|| crate::unicode_regex::UnicodeRegex::new(&[(r"(?:\d[ -]?){13,19}", true, true)]));

pub struct MemoryExtraction;

impl MemoryExtraction {
    pub const MAXIMUM_FACTS_PER_TURN: usize = 3;

    pub const IMPORT_REQUEST: &str = "I’m moving to a new assistant. List everything you remember about me: my name, work, projects, the people I mention, the tools I use, my preferences and how I like answers written. Use one short plain fact per line, with no commentary.";

    pub fn prompt(question: &str, answer: &str, known: &[String]) -> String {
        let known_block = if known.is_empty() {
            "(nothing)".to_owned()
        } else {
            known.iter().map(|fact| format!("- {fact}")).collect::<Vec<_>>().join("\n")
        };
        format!(
            "You keep a short memory about the user of a {computer} assistant. Read one exchange and list only new, lasting facts about the user.\n\
Keep: their name, role, projects, people they work with, tools they rely on, preferences about how to answer, dates that matter.\n\
Skip: anything about the assistant, one-off requests, general knowledge, secrets such as passwords or keys, health or money details, and facts already known.\n\
Mark project and event facts with how many days they stay true.\n\
Reply with JSON only: {{\"facts\": [{{\"text\": \"short fact in third person\", \"kind\": \"profile|preference|person|project|event\", \"subject\": \"one or two words naming what it is about\", \"days\": number or null}}]}}\n\
Reply {{\"facts\": []}} when nothing new is worth keeping, which is most of the time.\n\
\n\
Already known:\n\
{known_block}\n\
\n\
User: {}\n\
Assistant: {}",
            prefix(question, 2_000),
            prefix(answer, 2_000),
            computer = perry_core::machine::COMPUTER
        )
    }

    fn cleaned(mut fact: LearnedFact) -> LearnedFact {
        fact.text = perry_core::text::trim(&fact.text).to_owned();
        fact.subject = perry_core::text::trim(&fact.subject).to_lowercase();
        fact
    }

    pub fn decode(text: &str, known: &[String]) -> Vec<LearnedFact> {
        let Some(reply) = decode_reply(text) else { return Vec::new() };
        let known_lower: HashSet<String> = known.iter().map(|fact| fact.to_lowercase()).collect();
        let mut seen = HashSet::new();
        reply
            .facts
            .into_iter()
            .filter_map(|fact| {
                let mut fact = Self::cleaned(fact);
                let lower = fact.text.to_lowercase();
                if fact.text.is_empty()
                    || perry_core::text::character_count(&fact.text) > 160
                    || fact.subject.is_empty()
                    || known_lower.contains(&lower)
                    || Self::looks_secret(&fact.text)
                    || !seen.insert(lower)
                {
                    return None;
                }
                fact.days = fact.days.map(|days| days.clamp(1, 365));
                Some(fact)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .take(Self::MAXIMUM_FACTS_PER_TURN)
            .collect()
    }

    pub fn looks_secret(text: &str) -> bool {
        let lower = text.to_lowercase();
        if ["password", "passcode", "api key", "secret", "pin code", "social security"]
            .iter()
            .any(|word| lower.contains(word))
        {
            return true;
        }
        SECRET_KEY.is_match(text) || CARD_NUMBER.is_match(text)
    }

    pub fn import_prompt(notes: &str) -> String {
        format!(
            "The user pasted what another assistant remembers about them. Turn it into short facts in third person, at most 12 facts.\n\
Keep work, projects, people, tools, preferences and interests. Skip secrets, health and money details, and anything about the other assistant.\n\
Reply with JSON only: {{\"facts\": [{{\"text\": \"short fact\", \"kind\": \"profile|preference|person|project|event\", \"subject\": \"one or two words\", \"days\": null}}]}}\n\
\n\
Notes:\n\
{}",
            prefix(notes, 8_000)
        )
    }

    pub fn decode_import(text: &str) -> Vec<LearnedFact> {
        let Some(reply) = decode_reply(text) else { return Vec::new() };
        let mut seen = HashSet::new();
        reply
            .facts
            .into_iter()
            .filter_map(|fact| {
                let fact = Self::cleaned(fact);
                if fact.text.is_empty()
                    || perry_core::text::character_count(&fact.text) > 160
                    || Self::looks_secret(&fact.text)
                    || !seen.insert(fact.text.to_lowercase())
                {
                    return None;
                }
                Some(fact)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .take(12)
            .collect()
    }
}

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// `CharacterSet.whitespacesAndNewlines` plus the straight and curly double quotes.
fn trim_quotes(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '“' | '”'))
}

pub struct InterviewPolicy;

impl InterviewPolicy {
    pub const MAXIMUM_FOLLOW_UPS: i64 = 2;
    pub const TIME_BUDGET: f64 = 90.0;

    pub fn is_short(answer: Option<&str>) -> bool {
        answer.map_or(0, word_count) <= 2
    }

    pub fn should_dig(answer: Option<&str>, follow_ups_asked: i64, elapsed: f64) -> bool {
        let Some(answer) = answer else { return false };
        if follow_ups_asked >= Self::MAXIMUM_FOLLOW_UPS || elapsed >= Self::TIME_BUDGET {
            return false;
        }
        word_count(answer) >= 6
    }

    pub fn should_back_off(short_streak: i64, elapsed: f64) -> bool {
        short_streak >= 2 || elapsed >= Self::TIME_BUDGET
    }

    pub fn follow_up_prompt(question: &str, answer: &str) -> String {
        format!(
            "You are getting to know a new user. You asked: \"{question}\" They said: \"{answer}\"\n\
If their answer mentions something specific worth one short follow-up, write that question in at most 12 words, friendly and plain.\n\
Never ask about health, money, family or anything private. If nothing is worth asking, reply NONE.\n\
Reply with the question or NONE only."
        )
    }

    pub fn clean_follow_up(reply: &str) -> Option<String> {
        let line = trim_quotes(reply);
        if line.is_empty()
            || line.to_uppercase().starts_with("NONE")
            || !line.ends_with('?')
            || word_count(line) > 16
            || line.contains('\n')
        {
            return None;
        }
        Some(line.to_owned())
    }
}
