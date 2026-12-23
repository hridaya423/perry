use perry_brain::prompt::memory_extraction::{InterviewPolicy, MemoryExtraction};

const RICH: &str = "I design onboarding for a fintech startup in Berlin";

#[test]
fn test_dig_only_after_rich_answers_within_budget() {
    assert!(InterviewPolicy::should_dig(Some(RICH), 0, 20.0));
    assert!(!InterviewPolicy::should_dig(Some("Designer"), 0, 20.0));
    assert!(!InterviewPolicy::should_dig(None, 0, 20.0));
    assert!(!InterviewPolicy::should_dig(Some(RICH), 2, 20.0));
    assert!(!InterviewPolicy::should_dig(Some(RICH), 0, 95.0));
}

#[test]
fn test_back_off_after_two_short_answers_or_the_time_budget() {
    assert!(!InterviewPolicy::should_back_off(1, 30.0));
    assert!(InterviewPolicy::should_back_off(2, 30.0));
    assert!(InterviewPolicy::should_back_off(0, 90.0));
    assert!(InterviewPolicy::is_short(Some("yes")));
    assert!(InterviewPolicy::is_short(None));
    assert!(!InterviewPolicy::is_short(Some("mostly product design")));
}

#[test]
fn test_follow_up_cleaning() {
    assert_eq!(
        InterviewPolicy::clean_follow_up("\"Are you raising money right now?\"").as_deref(),
        Some("Are you raising money right now?")
    );
    assert!(InterviewPolicy::clean_follow_up("NONE").is_none());
    assert!(InterviewPolicy::clean_follow_up("That sounds great.").is_none());
}

#[test]
fn test_import_keeps_facts_and_drops_secrets() {
    let reply = r#"{"facts": [{"text": "Works as a product designer", "kind": "profile", "subject": "role"}, {"text": "API key is sk-abcdefghijklmnopqrs", "kind": "profile", "subject": "key"}]}"#;
    assert_eq!(
        MemoryExtraction::decode_import(reply).iter().map(|fact| fact.text.as_str()).collect::<Vec<_>>(),
        ["Works as a product designer"]
    );
}
