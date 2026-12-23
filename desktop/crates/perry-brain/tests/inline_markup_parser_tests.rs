use std::collections::BTreeSet;

use perry_brain::talk::inline_markup_parser::{DrawCommand, DrawVerb, InlineMarkupParser};

fn parser() -> InlineMarkupParser {
    InlineMarkupParser::new(["export", "field-1", "a", "b"].iter().map(|id| (*id).to_owned()).collect::<BTreeSet<_>>())
}

fn command(verb: DrawVerb, element_id: Option<&str>, label: Option<&str>) -> DrawCommand {
    DrawCommand::new(verb, element_id.map(str::to_owned), label.map(str::to_owned))
}

#[test]
fn test_passthrough() {
    let mut p = parser();
    let (text, commands) = p.feed("Hello there, no tags.");
    assert_eq!(text, "Hello there, no tags.");
    assert!(commands.is_empty());
}

#[test]
fn test_valid_ring_emits_label_and_command() {
    let mut p = parser();
    let (text, commands) = p.feed("Click ⟦ring export \"Export\"⟧ to save");
    assert_eq!(text, "Click Export to save");
    assert_eq!(commands, vec![command(DrawVerb::Ring, Some("export"), Some("Export"))]);
}

#[test]
fn test_tag_split_across_three_chunks() {
    let mut p = parser();
    let first = p.feed("Click ⟦ri");
    let second = p.feed("ng export \"Ex");
    let third = p.feed("port\"⟧ to save");
    assert_eq!(first.0 + &second.0 + &third.0, "Click Export to save");
    let commands: Vec<DrawCommand> = first.1.into_iter().chain(second.1).chain(third.1).collect();
    assert_eq!(commands, vec![command(DrawVerb::Ring, Some("export"), Some("Export"))]);
}

#[test]
fn test_invalid_id_keeps_text_drops_command() {
    let mut p = parser();
    let (text, commands) = p.feed("See ⟦point unknown \"here\"⟧ ok");
    assert_eq!(text, "See here ok");
    assert!(commands.is_empty());
}

#[test]
fn test_unknown_verb() {
    let mut p = parser();
    let (text, commands) = p.feed("Do ⟦dance export \"this\"⟧ now");
    assert_eq!(text, "Do this now");
    assert!(commands.is_empty());
}

#[test]
fn test_clear() {
    let mut p = parser();
    let (text, commands) = p.feed("⟦clear⟧done");
    assert_eq!(text, "done");
    assert_eq!(commands, vec![command(DrawVerb::Clear, None, None)]);
}

#[test]
fn test_two_tags_in_one_chunk() {
    let mut p = parser();
    let (text, commands) = p.feed("⟦point a⟧ then ⟦underline b \"B\"⟧");
    assert_eq!(text, " then B");
    assert_eq!(
        commands,
        vec![command(DrawVerb::Point, Some("a"), None), command(DrawVerb::Underline, Some("b"), Some("B"))]
    );
}

#[test]
fn test_unterminated_flush_at200_chars() {
    let mut p = parser();
    let inner = "x".repeat(201);
    let (text, commands) = p.feed(&format!("⟦{inner}"));
    assert_eq!(text, format!("⟦{inner}"));
    assert!(commands.is_empty());
    let next = p.feed("more ⟦point a⟧");
    assert_eq!(next.0, "more ");
    assert_eq!(next.1, vec![command(DrawVerb::Point, Some("a"), None)]);
}

#[test]
fn test_unterminated_flush_at_finish() {
    let mut p = parser();
    let fed = p.feed("text ⟦ring export \"lab");
    assert_eq!(fed.0, "text ");
    assert!(fed.1.is_empty());
    let done = p.finish();
    assert_eq!(done.0, "⟦ring export \"lab");
    assert!(done.1.is_empty());
}
