use perry_brain::talk::sentence_chunker::SentenceChunker;

#[test]
fn test_simple_sentence() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("Hello world. How are"), ["Hello world."]);
    assert_eq!(c.finish().as_deref(), Some("How are"));
}

#[test]
fn test_decimal_is_not_a_boundary() {
    let mut c = SentenceChunker::new();
    assert!(c.feed("Pi is 3.").is_empty());
    assert_eq!(c.feed("14159. More"), ["Pi is 3.14159."]);
    assert_eq!(c.finish().as_deref(), Some("More"));
}

#[test]
fn test_newline_is_a_boundary() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("First line\nSecond"), ["First line"]);
    assert_eq!(c.finish().as_deref(), Some("Second"));
}

#[test]
fn test_multiple_sentences_one_feed() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("One. Two. Three"), ["One.", "Two."]);
    assert_eq!(c.finish().as_deref(), Some("Three"));
}

#[test]
fn test_split_across_feeds() {
    let mut c = SentenceChunker::new();
    assert!(c.feed("Hel").is_empty());
    assert!(c.feed("lo.").is_empty());
    assert_eq!(c.feed(" Bye"), ["Hello."]);
    assert_eq!(c.finish().as_deref(), Some("Bye"));
}

#[test]
fn test_question_and_exclamation() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("Really? Yes! Done"), ["Really?", "Yes!"]);
    assert_eq!(c.finish().as_deref(), Some("Done"));
}

#[test]
fn test_cjk_terminators() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("你好。 再见"), ["你好。"]);
    assert_eq!(c.finish().as_deref(), Some("再见"));
}

#[test]
fn test_empty_finish() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("Done. "), ["Done."]);
    assert!(c.finish().is_none());
}

#[test]
fn test_first_chunk_flushes_at_a_long_clause() {
    let mut c = SentenceChunker::new();
    assert_eq!(c.feed("Open the File menu at the top left, then choose"), ["Open the File menu at the top left,"]);
    assert_eq!(c.feed(" Export, and pick PDF. Done"), ["then choose Export, and pick PDF."]);
    assert_eq!(c.finish().as_deref(), Some("Done"));
}

#[test]
fn test_short_first_clause_waits_for_the_sentence() {
    let mut c = SentenceChunker::new();
    assert!(c.feed("Yes, that is").is_empty());
    assert_eq!(c.feed(" right. Next"), ["Yes, that is right."]);
}
