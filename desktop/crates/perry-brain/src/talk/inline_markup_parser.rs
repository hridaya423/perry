use std::collections::BTreeSet;

use unicode_segmentation::UnicodeSegmentation;

use crate::geometry::CgRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawVerb {
    Point,
    Ring,
    Arrow,
    Underline,
    Caption,
    Clear,
}

impl DrawVerb {
    pub const ALL: [DrawVerb; 6] = [Self::Point, Self::Ring, Self::Arrow, Self::Underline, Self::Caption, Self::Clear];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Ring => "ring",
            Self::Arrow => "arrow",
            Self::Underline => "underline",
            Self::Caption => "caption",
            Self::Clear => "clear",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|verb| verb.raw_value() == raw)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawCommand {
    pub verb: DrawVerb,
    pub element_id: Option<String>,
    pub label: Option<String>,
    pub frame: Option<CgRect>,
    pub nearby_frames: Vec<CgRect>,
}

impl DrawCommand {
    pub fn new(verb: DrawVerb, element_id: Option<String>, label: Option<String>) -> Self {
        Self { verb, element_id, label, frame: None, nearby_frames: Vec::new() }
    }
}

const OPEN: &str = "\u{27E6}";
const CLOSE: &str = "\u{27E7}";
const BUFFER_LIMIT: usize = 200;

/// `InlineMarkupParser`: pulls `⟦verb target "label"⟧` drawing tags out of streamed text.
#[derive(Debug, Clone, Default)]
pub struct InlineMarkupParser {
    valid_element_ids: BTreeSet<String>,
    buffer: Vec<String>,
    buffering: bool,
}

fn is_blank(character: &str) -> bool {
    character == " " || character == "\t"
}

fn is_target_character(character: &str) -> bool {
    let mut chars = character.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return false };
    c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'
}

impl InlineMarkupParser {
    pub fn new(valid_element_ids: BTreeSet<String>) -> Self {
        Self { valid_element_ids, buffer: Vec::new(), buffering: false }
    }

    pub fn feed(&mut self, chunk: &str) -> (String, Vec<DrawCommand>) {
        let mut text = String::new();
        let mut commands = Vec::new();
        for character in chunk.graphemes(true) {
            if !self.buffering {
                if character == OPEN {
                    self.buffering = true;
                    self.buffer.clear();
                } else {
                    text += character;
                }
                continue;
            }
            if character == CLOSE {
                let (tag_text, command) = self.resolve_tag(&self.buffer);
                text += &tag_text;
                commands.extend(command);
                self.buffering = false;
                self.buffer.clear();
                continue;
            }
            self.buffer.push(character.to_owned());
            if self.buffer.len() > BUFFER_LIMIT {
                text += OPEN;
                text += &self.buffer.concat();
                self.buffering = false;
                self.buffer.clear();
            }
        }
        (text, commands)
    }

    pub fn finish(&mut self) -> (String, Vec<DrawCommand>) {
        let buffering = std::mem::take(&mut self.buffering);
        let buffer = std::mem::take(&mut self.buffer);
        if !buffering {
            return (String::new(), Vec::new());
        }
        (format!("{OPEN}{}", buffer.concat()), Vec::new())
    }

    fn resolve_tag(&self, inner: &[String]) -> (String, Option<DrawCommand>) {
        let mut rest: &[String] = inner;
        while rest.first().is_some_and(|c| is_blank(c)) {
            rest = &rest[1..];
        }
        let mut verb_token = String::new();
        while let Some(c) = rest.first().filter(|c| !is_blank(c) && c.as_str() != "\"") {
            verb_token += c;
            rest = &rest[1..];
        }
        while rest.first().is_some_and(|c| is_blank(c)) {
            rest = &rest[1..];
        }
        let mut target = None;
        let mut label = None;
        if rest.first().is_some_and(|c| c == "\"") {
            label = Self::quoted(&mut rest);
        } else if !rest.is_empty() {
            let mut token = String::new();
            while let Some(c) = rest.first().filter(|c| is_target_character(c)) {
                token += c;
                rest = &rest[1..];
            }
            target = (!token.is_empty()).then_some(token);
            while rest.first().is_some_and(|c| is_blank(c)) {
                rest = &rest[1..];
            }
            if rest.first().is_some_and(|c| c == "\"") {
                label = Self::quoted(&mut rest);
            }
        }
        let text = label.clone().unwrap_or_default();
        let Some(verb) = DrawVerb::from_raw(&verb_token) else { return (text, None) };
        if verb == DrawVerb::Clear {
            return (text, Some(DrawCommand::new(DrawVerb::Clear, None, label)));
        }
        match target {
            Some(target) if self.valid_element_ids.contains(&target) => {
                (text, Some(DrawCommand::new(verb, Some(target), label)))
            }
            _ => (text, None),
        }
    }

    fn quoted(rest: &mut &[String]) -> Option<String> {
        if rest.first().is_none_or(|c| c != "\"") {
            return None;
        }
        *rest = &rest[1..];
        let mut value = String::new();
        while let Some(c) = rest.first() {
            *rest = &rest[1..];
            if c == "\"" {
                return Some(value);
            }
            value += c;
        }
        Some(value)
    }
}
