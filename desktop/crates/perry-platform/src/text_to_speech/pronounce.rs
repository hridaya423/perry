//! Phonemes for the words Kokoro's lexicon lacks. sherpa-onnx 2 looks each word up and drops the
//! ones it does not find: every digit, and inflections such as "opened", because the lexicon is
//! [Misaki](https://github.com/hexgrad/misaki)'s, which derives those by rule.

use std::collections::HashMap;
use std::path::Path;

/// The lexicons sherpa-onnx is given, in its order: a later file's entry wins.
pub const LEXICONS: [&str; 2] = ["lexicon-us-en.txt", "lexicon-gb-en.txt"];

/// Words the rules below would get wrong, as words to say instead.
const SAID_AS: [(&str, &str); 26] = [
    ("api", "a p i"),
    ("dropbox", "drop box"),
    ("docx", "doc x"),
    ("github", "git hub"),
    ("gmail", "g mail"),
    ("gui", "gooey"),
    ("heic", "h e i c"),
    ("ios", "i o s"),
    ("jpg", "j peg"),
    ("json", "jay sawn"),
    ("linkedin", "linked in"),
    ("macos", "mac o s"),
    ("md", "m d"),
    ("onedrive", "one drive"),
    ("png", "p n g"),
    ("readme", "read me"),
    ("sql", "s q l"),
    ("toml", "tom el"),
    ("tsx", "t s x"),
    ("txt", "t x t"),
    ("url", "u r l"),
    ("wifi", "why fie"),
    ("xcode", "x code"),
    ("xlsx", "x l s x"),
    ("yaml", "yam el"),
    ("yml", "y m l"),
];

const SYMBOLS: [(char, &str); 22] = [
    ('&', "and"),
    ('@', "at"),
    ('#', "hash"),
    ('+', "plus"),
    ('=', "equals"),
    ('%', "percent"),
    ('/', "slash"),
    ('\\', "backslash"),
    ('~', "tilde"),
    ('^', "caret"),
    ('°', "degrees"),
    ('$', "dollars"),
    ('€', "euros"),
    ('£', "pounds"),
    ('¥', "yen"),
    ('©', "copyright"),
    ('®', "registered"),
    ('™', "trademark"),
    ('✓', "check"),
    ('→', "to"),
    ('½', "one half"),
    ('¼', "one quarter"),
];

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
const VOWEL_SOUNDS: &str = "AIOWYQaeiouɑɐɒæɔəɚɛɜɨɪʊʌᵊᵻ";

const SENTENCE_WORDS: usize = 5;
const CHUNK_WORDS: usize = 20;
const CHUNK_PHONEMES: usize = 350;

#[derive(Default)]
pub struct Pronouncer {
    lexicon: HashMap<String, String>,
}

enum Piece {
    Word(String),
    Mark(char),
}

impl Pronouncer {
    pub fn load(models: &Path) -> std::io::Result<Self> {
        let mut pronouncer = Self::default();
        for file in LEXICONS {
            pronouncer.add(&std::fs::read_to_string(models.join(file))?);
        }
        Ok(pronouncer)
    }

    /// Reads `word phone phone …` lines.
    pub fn add(&mut self, lexicon: &str) {
        for line in lexicon.lines() {
            let mut fields = line.split_ascii_whitespace();
            let Some(word) = fields.next() else { continue };
            let phones: String = fields.collect();
            if !phones.is_empty() {
                self.lexicon.insert(word.to_lowercase(), phones);
            }
        }
    }

    /// The IPA of `text`, one list of codepoints per chunk, when sherpa-onnx would drop a word of
    /// it. `None` when its own lookup finds them all.
    pub fn phonemes(&self, text: &str) -> Option<Vec<Vec<i32>>> {
        if self.knows_every_word(text) {
            return None;
        }
        let mut chunks = Vec::new();
        let (mut chunk, mut words) = (String::new(), 0);
        let mut end = |chunk: &mut String, words: &mut usize| {
            if *words > 0 {
                chunks.push(chunk.trim().chars().map(|c| c as i32).collect::<Vec<i32>>());
            }
            chunk.clear();
            *words = 0;
        };
        for piece in pieces(text) {
            match piece {
                Piece::Word(word) => {
                    for sound in self.word(&word) {
                        if words >= CHUNK_WORDS || chunk.len() >= CHUNK_PHONEMES * 2 {
                            end(&mut chunk, &mut words);
                        }
                        if !chunk.is_empty() {
                            chunk.push(' ');
                        }
                        chunk.push_str(&sound);
                        words += 1;
                    }
                }
                Piece::Mark(mark) => {
                    chunk.push(mark);
                    if ".!?".contains(mark) && words >= SENTENCE_WORDS {
                        end(&mut chunk, &mut words);
                    }
                }
            }
        }
        end(&mut chunk, &mut words);
        Some(chunks)
    }

    fn knows_every_word(&self, text: &str) -> bool {
        text.split(|c: char| c.is_whitespace() || ",.!?;:".contains(c)).filter(|word| !word.is_empty()).all(|word| {
            let word = word.to_lowercase();
            self.lexicon.contains_key(&word) || word.split('-').all(|part| self.lexicon.contains_key(part.trim()))
        })
    }

    /// The sounds of one written word, which may be several spoken ones.
    fn word(&self, written: &str) -> Vec<String> {
        let lower = written.to_lowercase();
        if let Some(found) = self.lexicon.get(&lower).filter(|_| lower.len() > 1 || lower == "a" || lower == "i") {
            return vec![found.clone()];
        }
        if let Some((_, said)) = SAID_AS.iter().find(|(word, _)| *word == lower) {
            return said.split(' ').flat_map(|word| self.part(word)).collect();
        }
        if let Some(derived) = self.derived(&lower) {
            return vec![derived];
        }
        let camel = camel_parts(written);
        if camel.len() > 1 {
            return camel.iter().flat_map(|part| self.word(part)).collect();
        }
        if let Some((first, second)) = self.compound(&lower) {
            return vec![first, second];
        }
        let letters: Vec<char> = written.chars().filter(|c| c.is_alphabetic()).collect();
        let capitals = letters.len() <= 5 && letters.iter().all(|c| c.is_uppercase());
        let unsayable = !lower.chars().any(|c| "aeiouy".contains(fold(c)));
        if capitals || unsayable || letters.len() == 1 {
            return letters.iter().filter_map(|letter| self.letter(*letter)).collect();
        }
        let sounded = letter_to_sound(&lower);
        if sounded.is_empty() {
            letters.iter().filter_map(|letter| self.letter(*letter)).collect()
        } else {
            vec![sounded]
        }
    }

    fn part(&self, word: &str) -> Vec<String> {
        match word.chars().next() {
            Some(letter) if word.len() == 1 => self.letter(letter).into_iter().collect(),
            _ => vec![self.lexicon.get(word).cloned().unwrap_or_else(|| letter_to_sound(word))],
        }
    }

    fn letter(&self, letter: char) -> Option<String> {
        let letter = fold(letter.to_lowercase().next()?);
        if letter == 'a' {
            return Some("ˈA".into());
        }
        self.lexicon.get(letter.to_string().as_str()).cloned()
    }

    /// Misaki's `-s`, `-ed` and `-ing` rules, and possessives and contractions of a known stem.
    fn derived(&self, word: &str) -> Option<String> {
        let stem = |stem: &str| self.lexicon.get(stem).filter(|_| stem.len() > 1);
        for (ending, sound) in [("'ll", "ᵊl"), ("'ve", "əv"), ("'re", "ɚ"), ("'d", "d")] {
            if let Some(found) = word.strip_suffix(ending).and_then(stem) {
                return Some(format!("{found}{sound}"));
            }
        }
        if let Some(found) = word.strip_suffix('\'').and_then(stem) {
            return Some(found.clone());
        }
        let plural = word
            .strip_suffix("'s")
            .and_then(stem)
            .or_else(|| word.strip_suffix('s').filter(|rest| !rest.ends_with('s')).and_then(stem))
            .or_else(|| word.strip_suffix("es").and_then(stem))
            .cloned()
            .or_else(|| word.strip_suffix("ies").and_then(|rest| stem(&format!("{rest}y")).cloned()));
        if let Some(found) = plural {
            let ending = match found.chars().last()? {
                'p' | 't' | 'k' | 'f' | 'θ' => "s",
                's' | 'z' | 'ʃ' | 'ʒ' | 'ʧ' | 'ʤ' => "ᵻz",
                _ => "z",
            };
            return Some(format!("{found}{ending}"));
        }
        let before = |ending: &str| {
            let rest = word.strip_suffix(ending)?;
            let mut letters = rest.chars().rev();
            let doubled = letters.next().zip(letters.next()).is_some_and(|(last, previous)| last == previous);
            stem(rest)
                .or_else(|| doubled.then(|| stem(&rest[..rest.len() - 1])).flatten())
                .or_else(|| stem(&format!("{rest}e")))
                .cloned()
        };
        let past =
            word.strip_suffix("ied").and_then(|rest| stem(&format!("{rest}y")).cloned()).or_else(|| before("ed"));
        if let Some(found) = past {
            let ending = match found.chars().last()? {
                't' | 'd' => "ᵻd",
                'p' | 'k' | 'f' | 'θ' | 's' | 'ʃ' | 'ʧ' => "t",
                _ => "d",
            };
            return Some(format!("{found}{ending}"));
        }
        before("ing").map(|found| format!("{found}ɪŋ"))
    }

    /// "filename" as two known words. Short words are left alone: a name would be cut in odd places.
    fn compound(&self, word: &str) -> Option<(String, String)> {
        if word.len() < 7 || !word.is_ascii() {
            return None;
        }
        (3..=word.len() - 3).rev().find_map(|at| {
            let (first, second) = word.split_at(at);
            Some((self.lexicon.get(first)?.clone(), self.lexicon.get(second)?.clone()))
        })
    }
}

fn camel_parts(word: &str) -> Vec<String> {
    let characters: Vec<char> = word.chars().collect();
    let mut parts = vec![String::new()];
    for (index, &c) in characters.iter().enumerate() {
        let after_lower = index > 0 && characters[index - 1].is_lowercase();
        let ends_capitals = index > 1
            && characters[index - 1].is_uppercase()
            && characters[index - 2].is_uppercase()
            && characters.get(index + 1).is_some_and(|next| next.is_lowercase());
        if c.is_uppercase() && (after_lower || ends_capitals) {
            parts.push(String::new());
        }
        parts.last_mut().expect("never empty").push(c);
    }
    parts
}

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ß' | 'ś' | 'š' | 'ş' => 's',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// A rough English reading of a word no list has, in the model's phoneme set.
fn letter_to_sound(word: &str) -> String {
    let letters: Vec<char> = word.chars().map(fold).filter(char::is_ascii_lowercase).collect();
    let vowel = |at: usize| letters.get(at).is_some_and(|c| "aeiouy".contains(*c));
    let mut sounds = String::new();
    let mut at = 0;
    while at < letters.len() {
        let rest: String = letters[at..].iter().take(4).collect();
        let last = |length: usize| at + length == letters.len();
        let group = [
            ("tion", "ʃən"),
            ("sion", "ʒən"),
            ("tch", "ʧ"),
            ("igh", "I"),
            ("ch", "ʧ"),
            ("sh", "ʃ"),
            ("th", "θ"),
            ("ph", "f"),
            ("wh", "w"),
            ("ck", "k"),
            ("ng", "ŋ"),
            ("qu", "kw"),
            ("ee", "i"),
            ("ea", "i"),
            ("oo", "u"),
            ("ai", "A"),
            ("ay", "A"),
            ("ei", "A"),
            ("ey", "A"),
            ("oa", "O"),
            ("ou", "W"),
            ("oi", "Y"),
            ("oy", "Y"),
            ("au", "ɔ"),
            ("aw", "ɔ"),
            ("ie", "i"),
            ("ar", "ɑɹ"),
            ("er", "ɜɹ"),
            ("ir", "ɜɹ"),
            ("ur", "ɜɹ"),
            ("or", "ɔɹ"),
        ]
        .into_iter()
        .find(|(spelling, _)| rest.starts_with(spelling) && !(spelling.ends_with('r') && vowel(at + 2)));
        if let Some((spelling, sound)) = group {
            sounds.push_str(sound);
            at += spelling.len();
            continue;
        }
        let c = letters[at];
        let next = letters.get(at + 1).copied();
        if at == 0 && matches!((c, next), ('k', Some('n')) | ('w', Some('r')) | ('g', Some('n'))) {
            at += 1;
            continue;
        }
        if !"aeiou".contains(c) && next == Some(c) {
            at += 1;
            continue;
        }
        let soft = next.is_some_and(|next| "eiy".contains(next));
        let silent_e_follows = !vowel(at + 1) && letters.get(at + 2) == Some(&'e') && at + 3 == letters.len();
        sounds.push_str(match c {
            'a' if silent_e_follows => "A",
            'e' if silent_e_follows => "i",
            'i' if silent_e_follows => "I",
            'o' if silent_e_follows => "O",
            'u' if silent_e_follows => "ju",
            'a' if last(1) => "ə",
            'e' if last(1) && at > 1 => "",
            'i' if last(1) => "i",
            'o' if last(1) => "O",
            'a' => "æ",
            'e' => "ɛ",
            'i' => "ɪ",
            'o' => "ɑ",
            'u' => "ʌ",
            'y' if at == 0 => "j",
            'y' if last(1) => "i",
            'y' => "ɪ",
            'c' if soft => "s",
            'c' | 'q' => "k",
            'g' => "ɡ",
            'j' => "ʤ",
            'r' => "ɹ",
            'x' => "ks",
            'b' => "b",
            'd' => "d",
            'f' => "f",
            'h' => "h",
            'k' => "k",
            'l' => "l",
            'm' => "m",
            'n' => "n",
            'p' => "p",
            's' => "s",
            't' => "t",
            'v' => "v",
            'w' => "w",
            'z' => "z",
            _ => "",
        });
        at += 1;
    }
    if let Some((index, _)) = sounds.char_indices().find(|(_, c)| VOWEL_SOUNDS.contains(*c)) {
        sounds.insert(index, 'ˈ');
    }
    sounds
}

/// The words and pause marks of `text`, with numbers, times and symbols written out.
fn pieces(text: &str) -> Vec<Piece> {
    let characters: Vec<char> = text.chars().map(|c| if c == '’' { '\'' } else { c }).collect();
    let at = |index: usize| characters.get(index).copied().unwrap_or(' ');
    let mut found = Vec::new();
    let say = |found: &mut Vec<Piece>, words: &str| {
        found.extend(words.split(' ').map(|word| Piece::Word(word.to_owned())));
    };
    let mut index = 0;
    while index < characters.len() {
        let c = at(index);
        if c.is_ascii_digit() {
            index = number(&characters, index, &mut found);
            continue;
        }
        if c.is_alphabetic() {
            let start = index;
            while at(index).is_alphabetic() || (at(index) == '\'' && at(index + 1).is_alphabetic()) {
                index += 1;
            }
            if at(index) == '\'' && matches!(at(index - 1), 's' | 'S') {
                index += 1;
            }
            found.push(Piece::Word(characters[start..index].iter().collect()));
            continue;
        }
        let between = index > 0 && at(index - 1).is_alphanumeric() && at(index + 1).is_alphanumeric();
        if c == '.' && between {
            say(&mut found, "dot");
        } else if ",.;:!?—…".contains(c) {
            found.push(Piece::Mark(c));
        } else if matches!(c, '$' | '€' | '£' | '¥') && at(index + 1).is_ascii_digit() {
            index = number(&characters, index + 1, &mut found);
            let scale = match at(index).to_ascii_lowercase() {
                'k' => Some("thousand"),
                'm' => Some("million"),
                'b' => Some("billion"),
                _ => None,
            };
            if let Some(scale) = scale.filter(|_| !at(index + 1).is_alphabetic()) {
                say(&mut found, scale);
                index += 1;
            }
            let name = SYMBOLS.iter().find(|(symbol, _)| *symbol == c).map_or("", |(_, name)| name);
            say(&mut found, name);
            continue;
        } else if c == '-' && at(index + 1).is_ascii_digit() && !at(index.wrapping_sub(1)).is_alphanumeric() {
            say(&mut found, "minus");
        } else if let Some((_, name)) = SYMBOLS.iter().find(|(symbol, _)| *symbol == c) {
            say(&mut found, name);
        }
        index += 1;
    }
    found
}

/// Says the number starting at `start`, and returns where it ends.
fn number(characters: &[char], start: usize, found: &mut Vec<Piece>) -> usize {
    let at = |index: usize| characters.get(index).copied().unwrap_or(' ');
    let mut index = start;
    let mut digits = String::new();
    let mut grouped = false;
    loop {
        if at(index).is_ascii_digit() {
            digits.push(at(index));
            index += 1;
        } else if at(index) == ','
            && (1..=3).all(|step| at(index + step).is_ascii_digit())
            && !at(index + 4).is_ascii_digit()
        {
            grouped = true;
            index += 1;
        } else {
            break;
        }
    }
    let mut say = |words: &str| found.extend(words.split(' ').map(|word| Piece::Word(word.to_owned())));
    let value =
        digits.parse::<u64>().ok().filter(|_| digits == "0" || (!digits.starts_with('0') && digits.len() <= 15));
    let suffix: String = [at(index), at(index + 1)].iter().collect::<String>().to_lowercase();
    if at(index) == ':'
        && at(index + 1).is_ascii_digit()
        && at(index + 2).is_ascii_digit()
        && !at(index + 3).is_ascii_digit()
    {
        let minutes = (at(index + 1) as u64 - 48) * 10 + (at(index + 2) as u64 - 48);
        say(&spelled(value.unwrap_or(0)));
        match minutes {
            0 => {}
            1..=9 => say(&format!("oh {}", spelled(minutes))),
            _ => say(&spelled(minutes)),
        }
        return index + 3;
    }
    let Some(value) = value else {
        for digit in digits.chars() {
            say(ONES[digit.to_digit(10).unwrap_or(0) as usize]);
        }
        return index;
    };
    if matches!(suffix.as_str(), "st" | "nd" | "rd" | "th") && !at(index + 2).is_alphabetic() {
        say(&ordinal(value));
        return index + 2;
    }
    let decimal = at(index) == '.' && at(index + 1).is_ascii_digit();
    if !grouped && !decimal && digits.len() == 4 && (1900..2100).contains(&value) && !(2000..2010).contains(&value) {
        say(&spelled(value / 100));
        match value % 100 {
            0 => say("hundred"),
            rest @ 1..=9 => say(&format!("oh {}", spelled(rest))),
            rest => say(&spelled(rest)),
        }
    } else {
        say(&spelled(value));
    }
    if decimal {
        say("point");
        index += 1;
        while at(index).is_ascii_digit() {
            say(ONES[at(index) as usize - 48]);
            index += 1;
        }
    }
    let meridiem: String = [at(index), at(index + 1)].iter().collect::<String>().to_lowercase();
    if matches!(meridiem.as_str(), "am" | "pm") && !at(index + 2).is_alphabetic() {
        found.extend(meridiem.chars().map(|letter| Piece::Word(letter.to_string())));
        index += 2;
    }
    index
}

fn spelled(value: u64) -> String {
    if value < 20 {
        return ONES[value as usize].to_owned();
    }
    if value < 100 {
        let tens = TENS[(value / 10) as usize];
        return if value.is_multiple_of(10) {
            tens.to_owned()
        } else {
            format!("{tens} {}", ONES[(value % 10) as usize])
        };
    }
    let scales =
        [(1_000_000_000_000, "trillion"), (1_000_000_000, "billion"), (1_000_000, "million"), (1_000, "thousand")];
    let (scale, name) = scales.into_iter().find(|(scale, _)| value >= *scale).unwrap_or((100, "hundred"));
    let head = format!("{} {name}", spelled(value / scale));
    if value.is_multiple_of(scale) { head } else { format!("{head} {}", spelled(value % scale)) }
}

fn ordinal(value: u64) -> String {
    let words = spelled(value);
    let (head, last) = words.rsplit_once(' ').map_or(("", words.as_str()), |(head, last)| (head, last));
    let last = match last {
        "one" => "first".to_owned(),
        "two" => "second".to_owned(),
        "three" => "third".to_owned(),
        "five" => "fifth".to_owned(),
        "eight" => "eighth".to_owned(),
        "nine" => "ninth".to_owned(),
        "twelve" => "twelfth".to_owned(),
        other => match other.strip_suffix('y') {
            Some(stem) => format!("{stem}ieth"),
            None => format!("{other}th"),
        },
    };
    if head.is_empty() { last } else { format!("{head} {last}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEXICON: &str = "a A\ni ˈ I\nm ˈ ɛ m\np p ˈ i\nopen ˈ O p ᵊ n\nthree θ ɹ ˈ i\nthirty θ ˈ ɜ ɹ ɾ i\n\
        dot d ˈ ɑ t\ngit ɡ ˈ ɪ t\nhub h ˈ ʌ b\ncom k ˈ ɑ m\nfile f ˈ I l\nthe ð ə\nx ˈ ɛ k s\nq k j ˈ u\n";
    /// Every phoneme of the model's `tokens.txt` that Perry writes.
    const TOKENS: &str = " ;:,.!?—…AIOQWYSTabcdefhijklmnopqrstuvwxyzɑɐɒæɔəɚɛɜɡɪŋθɹɾʃʒʤʧʊʌˈˌᵊᵻð";

    #[test]
    fn no_word_of_a_reply_is_dropped() {
        let mut pronouncer = Pronouncer::default();
        pronouncer.add(LEXICON);
        assert_eq!(pronouncer.phonemes("Open the file."), None);
        for (written, spoken_words) in
            [("opened", 1), ("files", 1), ("3:30pm", 4), ("github.com", 4), ("Zuleika", 1), ("Żółć", 1), ("XQ7", 3)]
        {
            let chunks = pronouncer.phonemes(written).unwrap_or_else(|| panic!("{written} was left to the lexicon"));
            let sounds: String = chunks.concat().iter().filter_map(|&c| char::from_u32(c as u32)).collect();
            assert!(sounds.split(' ').count() >= spoken_words, "{written}: {sounds}");
            assert!(sounds.chars().any(|c| VOWEL_SOUNDS.contains(c)), "{written} is silent: {sounds}");
            assert!(sounds.chars().all(|c| TOKENS.contains(c)), "{written} has a sound the model lacks: {sounds}");
        }
        assert_eq!(pronouncer.word("opened"), ["ˈOpᵊnd"]);
        assert_eq!(pronouncer.word("files"), ["fˈIlz"]);
    }
}
