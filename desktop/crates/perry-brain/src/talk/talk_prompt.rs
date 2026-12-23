use std::collections::BTreeSet;

use super::deixis_resolver::{DeixisBinding, DeixisResolver, ObservedElement};

#[derive(Debug, Clone, PartialEq)]
pub struct ElementIndexEntry {
    pub compact_id: String,
    pub element: ObservedElement,
}

/// `ElementIndex`: short ids (`e1`, `e2`, …) the model uses to name on-screen elements.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementIndex {
    pub entries: Vec<ElementIndexEntry>,
}

impl ElementIndex {
    pub fn new(elements: &[ObservedElement], prefix: &str) -> Self {
        Self {
            entries: elements
                .iter()
                .enumerate()
                .map(|(offset, element)| ElementIndexEntry {
                    compact_id: format!("{prefix}{}", offset + 1),
                    element: element.clone(),
                })
                .collect(),
        }
    }

    pub fn valid_ids(&self) -> BTreeSet<String> {
        self.entries.iter().map(|entry| entry.compact_id.clone()).collect()
    }

    pub fn element(&self, compact_id: &str) -> Option<&ObservedElement> {
        self.entries.iter().find(|entry| entry.compact_id == compact_id).map(|entry| &entry.element)
    }

    pub fn compact_id(&self, element_id: &str) -> Option<&str> {
        self.entries.iter().find(|entry| entry.element.id == element_id).map(|entry| entry.compact_id.as_str())
    }
}

pub struct TalkPrompt;

impl TalkPrompt {
    pub fn context(
        index: &ElementIndex,
        bindings: &[DeixisBinding],
        memory: Option<&str>,
        skill: Option<&str>,
    ) -> String {
        let mut parts = Vec::new();
        if !index.entries.is_empty() {
            let lines: Vec<String> = index
                .entries
                .iter()
                .map(|entry| {
                    format!(
                        "{} {} \"{}\" window {}",
                        entry.compact_id, entry.element.role, entry.element.label, entry.element.window_id
                    )
                })
                .collect();
            parts.push(format!("Elements on screen:\n{}", lines.join("\n")));
        }
        let context_lines = DeixisResolver::context_lines(bindings);
        if !context_lines.is_empty() {
            parts.push(format!("What the user pointed at:\n{}", context_lines.join("\n")));
        }
        if let Some(memory) = memory.filter(|memory| !memory.is_empty()) {
            parts.push(format!("Memory:\n{memory}"));
        }
        if let Some(skill) = skill.filter(|skill| !skill.is_empty()) {
            parts.push(skill.to_owned());
        }
        parts.join("\n\n")
    }
}
