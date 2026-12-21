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
        self.buffer += text;
        let characters: Vec<(usize, &str)> = self.buffer.grapheme_indices(true).collect();
        let Some(cut) = Self::last_boundary(&characters).or_else(|| self.first_clause_cut(&characters)) else {
            return Vec::new();
        };
        self.started = true;
        let end_of = |position: usize| characters.get(position).map_or(self.buffer.len(), |(offset, _)| *offset);
        let mut sentences = Vec::new();
        let mut start = 0;
        for index in 0..cut {
            if Self::is_boundary(&characters, index) {
                Self::emit(&self.buffer[end_of(start)..end_of(index + 1)], &mut sentences);
                start = index + 1;
            }
        }
        Self::emit(&self.buffer[end_of(start)..end_of(cut)], &mut sentences);
        self.buffer = self.buffer[end_of(cut)..].to_owned();
        sentences
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = perry_core::text::trim(&self.buffer).to_owned();
        self.buffer.clear();
        (!rest.is_empty()).then_some(rest)
    }

    fn first_clause_cut(&self, characters: &[(usize, &str)]) -> Option<usize> {
        if self.started {
            return None;
        }
        for (index, (_, character)) in characters.iter().enumerate() {
            let next = index + 1;
            if next >= FIRST_CLAUSE_MINIMUM
                && CLAUSE_MARKS.contains(character)
                && characters.get(next).is_some_and(|(_, following)| is_whitespace(following))
            {
                return Some(next);
            }
        }
        None
    }

    fn last_boundary(characters: &[(usize, &str)]) -> Option<usize> {
        (0..characters.len()).filter(|index| Self::is_boundary(characters, *index)).map(|index| index + 1).next_back()
    }

    fn is_boundary(characters: &[(usize, &str)], index: usize) -> bool {
        let character = characters[index].1;
        if character == "\n" {
            return true;
        }
        TERMINATORS.contains(&character) && characters.get(index + 1).is_some_and(|(_, next)| is_whitespace(next))
    }

    fn emit(slice: &str, sentences: &mut Vec<String>) {
        let trimmed = perry_core::text::trim(slice);
        if !trimmed.is_empty() {
            sentences.push(trimmed.to_owned());
        }
    }
}
