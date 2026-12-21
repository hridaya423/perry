use perry_brain::prompt::memory_extraction::MemoryExtraction;

#[test]
fn test_decodes_facts_and_drops_known_secret_and_duplicate_ones() {
    let reply = r#"Sure. {"facts": [
  {"text": "Manager is Sam", "kind": "person", "subject": "Manager", "days": null},
  {"text": "Works at Acme", "kind": "profile", "subject": "employer"},
  {"text": "Password is hunter2", "kind": "profile", "subject": "password"},
  {"text": "manager is sam", "kind": "person", "subject": "manager"},
  {"text": "Launch on Friday", "kind": "event", "subject": "launch", "days": 900}
]}"#;
    let facts = MemoryExtraction::decode(reply, &["Works at Acme".to_owned()]);
    assert_eq!(facts.iter().map(|fact| fact.text.as_str()).collect::<Vec<_>>(), ["Manager is Sam", "Launch on Friday"]);
    assert_eq!(facts.first().map(|fact| fact.subject.as_str()), Some("manager"));
    assert_eq!(facts.last().and_then(|fact| fact.days), Some(365));
}

#[test]
fn test_empty_and_malformed_replies_keep_nothing() {
    assert!(MemoryExtraction::decode(r#"{"facts": []}"#, &[]).is_empty());
    assert!(MemoryExtraction::decode("I could not find anything.", &[]).is_empty());
}

#[test]
fn test_secrets_are_recognised() {
    assert!(MemoryExtraction::looks_secret("Their key is sk-proj-abcdefghijklmnop"));
    assert!(MemoryExtraction::looks_secret("Card 4242 4242 4242 4242"));
    assert!(!MemoryExtraction::looks_secret("Prefers short answers"));
}

#[test]
fn test_at_most_three_facts_per_turn() {
    let rows: Vec<String> =
        (1..=5).map(|n| format!(r#"{{"text": "Fact {n}", "kind": "profile", "subject": "s{n}"}}"#)).collect();
    assert_eq!(MemoryExtraction::decode(&format!(r#"{{"facts": [{}]}}"#, rows.join(",")), &[]).len(), 3);
}

#[test]
fn test_a_closing_brace_before_the_first_opening_brace_keeps_nothing() {
    assert!(MemoryExtraction::decode("} no facts {", &[]).is_empty());
}
