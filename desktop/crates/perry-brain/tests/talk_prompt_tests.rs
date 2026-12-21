use std::collections::BTreeSet;

use perry_brain::geometry::{CgPoint, CgRect};
use perry_brain::talk::deixis_resolver::{DeixisBinding, ObservedElement};
use perry_brain::talk::talk_prompt::{ElementIndex, TalkPrompt};

fn element(id: &str, label: &str) -> ObservedElement {
    ObservedElement::new(id, "AXButton", label, CgRect::new(0.0, 0.0, 10.0, 10.0), 42)
}

#[test]
fn test_element_index_deterministic_ids() {
    let index = ElementIndex::new(&[element("ax-export", "Export"), element("ax-save", "Save")], "e");
    assert_eq!(index.entries.iter().map(|entry| entry.compact_id.as_str()).collect::<Vec<_>>(), ["e1", "e2"]);
    assert_eq!(index.valid_ids(), ["e1", "e2"].iter().map(|id| (*id).to_owned()).collect::<BTreeSet<_>>());
    assert_eq!(index.element("e1").map(|element| element.id.as_str()), Some("ax-export"));
    assert_eq!(index.compact_id("ax-save"), Some("e2"));
    assert!(index.element("e3").is_none());
}

#[test]
fn test_context_contains_elements_bindings_memory_skill() {
    let index = ElementIndex::new(&[element("ax-export", "Export")], "e");
    let binding = DeixisBinding {
        word: "this".into(),
        time: 1.0,
        point: CgPoint::new(5.0, 5.0),
        window_id: Some(42),
        element: Some(index.entries[0].element.clone()),
        is_window_level: false,
    };
    let prompt = TalkPrompt::context(&index, &[binding], Some("User likes dark mode."), Some("Figma skill body"));
    assert!(prompt.contains("e1 AXButton \"Export\" window 42"));
    assert!(prompt.contains("(1) \"this\" → AXButton \"Export\" in window 42"));
    assert!(prompt.contains("Memory:\nUser likes dark mode."));
    assert!(prompt.contains("Figma skill body"));
}

#[test]
fn test_empty_context_is_empty() {
    assert_eq!(TalkPrompt::context(&ElementIndex::new(&[], "e"), &[], None, None), "");
}
