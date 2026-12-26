use unicode_segmentation::UnicodeSegmentation;

const TERMINATORS: [&str; 7] = [".", "?", "!", "…", "。", "！", "？"];
const CLAUSE_MARKS: [&str; 7] = [",", ";", ":", "—", "，", "；", "："];
const FIRST_CLAUSE_MINIMUM: usize = 28;

fn is_whitespace(character: &str) -> bool {
    character.chars().next().is_some_and(char::is_whitespace)
}

/// `SentenceChunker`: cuts streamed text into sentences to speak, with an early first clause.
#[derive(Debug, Clone, Default)]
pub struct SentenceChunker {
    buffer: String,
    started: bool,
}

impl SentenceChunker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, text: &str) -> Vec<String> {
        // Appending can extend the last grapheme and change what follows the preceding mark.
        let tail = self.buffer.grapheme_indices(true).nth_back(1).map_or(0, |(offset, _)| offset);
        self.buffer += text;
        let mut characters = self.buffer[tail..].grapheme_indices(true).peekable();
        let mut sentences = Vec::new();
        let mut clause = None;
        let mut start = 0;
        while let Some((offset, character)) = characters.next() {
            let end = tail + offset + character.len();
            let followed_by_space = characters.peek().is_some_and(|(_, next)| is_whitespace(next));
            if character == "\n" || (followed_by_space && TERMINATORS.contains(&character)) {
                Self::emit(&self.buffer[start..end], &mut sentences);
                start = end;
            } else if !self.started
                && start == 0
                && clause.is_none()
                && followed_by_space
                && CLAUSE_MARKS.contains(&character)
                && self.buffer[..end].graphemes(true).nth(FIRST_CLAUSE_MINIMUM - 1).is_some()
            {
                clause = Some(end);
            }
        }
        if start == 0
            && let Some(end) = clause
        {
            Self::emit(&self.buffer[..end], &mut sentences);
            start = end;
        }
        if start > 0 {
            self.started = true;
            self.buffer.drain(..start);
        }
        sentences
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = perry_core::text::trim(&self.buffer).to_owned();
        self.buffer.clear();
        (!rest.is_empty()).then_some(rest)
    }

    fn emit(slice: &str, sentences: &mut Vec<String>) {
        let trimmed = perry_core::text::trim(slice);
        if !trimmed.is_empty() {
            sentences.push(trimmed.to_owned());
        }
    }
}
