use std::sync::LazyLock;

use fancy_regex::{Captures, Regex};

use crate::unicode_regex::UnicodeRegex;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| regex(r"^#{1,6}\s+"));
static BULLET: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:[-*+•]|\d{1,2}[.)])\s+"));
static QUOTE: LazyLock<Regex> = LazyLock::new(|| regex(r"^>\s*"));
static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"!?\[([^\]]+)\]\([^)]*\)"));
static URL: LazyLock<Regex> = LazyLock::new(|| regex(r"https?://(?:www\.)?([^/\s)]+)[^\s)]*"));
static FILE_PATH: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:~|/Users/[^/\s]+)?(?:/[\w.\- ]+)+/([\w.\-]+\.\w+)"));
static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| regex(r"(\*\*|__|\*|`)(.+?)\1"));
static PERCENT: LazyLock<Regex> = LazyLock::new(|| regex(r"(\d)\s?%"));
static DOLLARS: LazyLock<UnicodeRegex> =
    LazyLock::new(|| UnicodeRegex::new(&[(r"\$(\d[\d,]*(?:\.\d+)?)([kKmMbB])?", false, true)]));
static RANGE: LazyLock<Regex> = LazyLock::new(|| regex(r"(\d)\s?–\s?(\d)"));
static FOR_EXAMPLE: LazyLock<UnicodeRegex> = LazyLock::new(|| UnicodeRegex::new(&[(r"e\.g\.\s?", true, false)]));
static THAT_IS: LazyLock<UnicodeRegex> = LazyLock::new(|| UnicodeRegex::new(&[(r"i\.e\.\s?", true, false)]));
static ET_CETERA: LazyLock<UnicodeRegex> = LazyLock::new(|| UnicodeRegex::new(&[(r"etc\.", true, false)]));
static NUMBER: LazyLock<UnicodeRegex> =
    LazyLock::new(|| UnicodeRegex::new(&[(r"\d{1,3}(?:,\d{3})+", true, true), (r"\d+(?:\.\d+)?", true, true)]));
static SPACES: LazyLock<Regex> = LazyLock::new(|| regex(r"\s{2,}"));
static PC_CHORD: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(?:(?:Ctrl|Alt|Shift|Win|Super)(?:\+[A-Za-z0-9]+)+|Ctrl\b)"));

const OPTION_KEY: &str = if cfg!(target_os = "macos") { "Option " } else { "Alt " };
const COMMAND_KEY: &str = if cfg!(target_os = "macos") {
    "Command "
} else if cfg!(windows) {
    "Windows "
} else {
    "Super "
};

const KEYS: [(&str, &str); 13] = [
    ("⌘", COMMAND_KEY),
    ("⌥", OPTION_KEY),
    ("⌃", "Control "),
    ("⇧", "Shift "),
    ("↩", "Return "),
    ("⎋", "Escape "),
    ("⌫", "Delete "),
    ("→", " to "),
    ("←", " from "),
    (" & ", " and "),
    ("≈", "about "),
    ("±", "plus or minus "),
    ("°", " degrees"),
];

fn is_newline(c: char) -> bool {
    matches!(c, '\u{000A}'..='\u{000D}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_horizontal_whitespace(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !is_newline(c))
}

fn replace(regex: &Regex, text: &str, replacement: impl Fn(&Captures) -> String) -> String {
    regex.replace_all(text, |captures: &Captures| replacement(captures)).into_owned()
}

/// `SpeechText.Stream`: markdown to speakable text, keeping code-fence state across chunks.
#[derive(Debug, Clone, Default)]
pub struct SpeechTextStream {
    in_fence: bool,
}

impl SpeechTextStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next(&mut self, text: &str, spell_numbers: bool) -> String {
        if !self.in_fence {
            let line = text.trim_matches(is_horizontal_whitespace);
            if is_plain_sentence(line) {
                return end_sentence(line);
            }
        }

        let mut lines = Vec::new();
        for raw in text.split(is_newline) {
            let line = raw.trim_matches(is_horizontal_whitespace);
            if line.starts_with("```") {
                self.in_fence = !self.in_fence;
                continue;
            }
            if self.in_fence || line.chars().all(|c| "-=*_|: ".contains(c)) {
                continue;
            }
            let line = HEADING.replace(line, "").into_owned();
            let line = BULLET.replace(&line, "").into_owned();
            let line = QUOTE.replace(&line, "").into_owned();
            lines.push(line);
        }
        speakable(&lines, spell_numbers)
    }
}

pub fn prepare(text: &str, spell_numbers: bool) -> String {
    SpeechTextStream::new().next(text, spell_numbers)
}

fn is_plain_sentence(line: &str) -> bool {
    // A final period, including one added by end_sentence, can complete "etc.".
    let body = line.strip_suffix('.').unwrap_or(line);
    body.starts_with(char::is_alphabetic)
        && body.chars().all(|c| c.is_alphabetic() || " ,!?…:;'’‘“”。，！？".contains(c))
        && !body.contains("  ")
        && !body.contains("Ctrl")
        && !body.ends_with("etc")
}

fn end_sentence(line: &str) -> String {
    match line.chars().last() {
        Some(last) if !".?!…:;,".contains(last) => format!("{line}."),
        _ => line.to_owned(),
    }
}

fn speakable(lines: &[String], spell_numbers: bool) -> String {
    let mut spoken = lines.iter().map(|line| end_sentence(line)).collect::<Vec<_>>().join(" ");
    spoken = replace(&LINK, &spoken, |captures| captures[1].to_owned());
    spoken = replace(&URL, &spoken, |captures| captures[1].split('.').collect::<Vec<_>>().join(" dot "));
    spoken = replace(&FILE_PATH, &spoken, |captures| captures[1].to_owned());
    spoken = replace(&EMPHASIS, &spoken, |captures| captures[2].to_owned());
    spoken = spoken.replace('`', "");
    spoken = expand_symbols(&spoken);
    if spell_numbers {
        spoken = expand_numbers(&spoken);
    }
    let collapsed = SPACES.replace_all(&spoken, " ");
    collapsed.trim_matches(is_horizontal_whitespace).to_owned()
}

/// `Ctrl+Alt` as a voice should say it: "Control Alt".
fn say_pc_chords(text: &str) -> String {
    if cfg!(target_os = "macos") {
        return text.to_owned();
    }
    replace(&PC_CHORD, text, |captures| {
        captures[0]
            .split('+')
            .map(|key| match key {
                "Ctrl" => "Control",
                "Win" => "Windows",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" ")
    })
}

fn expand_symbols(text: &str) -> String {
    let mut text = say_pc_chords(text);
    for (symbol, word) in KEYS {
        text = text.replace(symbol, word);
    }
    text = replace(&PERCENT, &text, |captures| format!("{} percent", &captures[1]));
    text = DOLLARS.replace(&text, |captures| {
        let scale = captures.get(2).map_or("", |scale| match scale.as_str().to_lowercase().as_str() {
            "k" => " thousand",
            "m" => " million",
            "b" => " billion",
            _ => "",
        });
        format!("{}{scale} dollars", &captures[1])
    });
    text = replace(&RANGE, &text, |captures| format!("{} to {}", &captures[1], &captures[2]));
    text = FOR_EXAMPLE.replace(&text, |_| "for example ".into());
    text = THAT_IS.replace(&text, |_| "that is ".into());
    ET_CETERA.replace(&text, |_| "and so on.".into())
}

fn expand_numbers(text: &str) -> String {
    NUMBER.replace(text, |captures| {
        let matched = &captures[0];
        let digits = matched.replace(',', "");
        if digits.chars().count() == 4
            && !digits.contains('.')
            && let Ok(year) = digits.parse::<i64>()
            && (1900..=2099).contains(&year)
        {
            return spoken_year(year);
        }
        match ascii_number(&digits) {
            Some(value) => spell_out(value),
            None => matched.to_owned(),
        }
    })
}

/// `Double(_:)` accepts only ASCII digits.
fn ascii_number(digits: &str) -> Option<f64> {
    if !digits.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    digits.parse().ok()
}

fn spoken_year(year: i64) -> String {
    let (high, low) = (year / 100, year % 100);
    if year % 1000 < 10 && year >= 2000 {
        return spell_out(year as f64);
    }
    let tail = if low == 0 {
        "hundred".to_owned()
    } else if low < 10 {
        format!("oh {}", spell_out(low as f64))
    } else {
        spell_out(low as f64)
    };
    format!("{} {tail}", spell_out(high as f64))
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const SCALES: [(u128, &str); 6] = [
    (1_000_000_000_000_000_000, "quintillion"),
    (1_000_000_000_000_000, "quadrillion"),
    (1_000_000_000_000, "trillion"),
    (1_000_000_000, "billion"),
    (1_000_000, "million"),
    (1_000, "thousand"),
];

fn spell_integer(value: u128) -> String {
    if value < 20 {
        return ONES[value as usize].to_owned();
    }
    if value < 100 {
        let (tens, ones) = (value / 10, value % 10);
        return if ones == 0 {
            TENS[tens as usize].to_owned()
        } else {
            format!("{}-{}", TENS[tens as usize], ONES[ones as usize])
        };
    }
    if value < 1_000 {
        let (hundreds, rest) = (value / 100, value % 100);
        let head = format!("{} hundred", ONES[hundreds as usize]);
        return if rest == 0 { head } else { format!("{head} {}", spell_integer(rest)) };
    }
    for (scale, name) in SCALES {
        if value >= scale {
            let (count, rest) = (value / scale, value % scale);
            let head = format!("{} {name}", spell_integer(count));
            return if rest == 0 { head } else { format!("{head} {}", spell_integer(rest)) };
        }
    }
    value.to_string()
}

/// `NumberFormatter` with `.spellOut` in `en_US`: ICU's `%spellout-numbering` rules.
pub fn spell_out(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let negative = value < 0.0;
    let magnitude = value.abs();
    let whole = magnitude.trunc();
    let mut text = if whole < 1e21 { spell_integer(whole as u128) } else { format!("{whole}") };
    let shortest = format!("{magnitude}");
    if let Some((_, fraction)) = shortest.split_once('.') {
        text += " point";
        for digit in fraction.chars().filter_map(|c| c.to_digit(10)) {
            text += " ";
            text += ONES[digit as usize];
        }
    }
    if negative { format!("minus {text}") } else { text }
}
