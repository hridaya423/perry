use perry_guide::wake_word_gate::WakeWordGate;

#[test]
fn test_disabled_by_default_never_matches() {
    let gate = WakeWordGate::default();
    assert!(!gate.enabled);
    assert_eq!(gate.match_in_transcript("hey perry rename the files"), None);
}

#[test]
fn test_enabled_gate_extracts_command_text() {
    let gate = WakeWordGate::enabled(true);
    assert_eq!(gate.match_in_transcript("Hey Perry, rename the files").as_deref(), Some("rename the files"));
    assert_eq!(gate.match_in_transcript("HEY PERRY RENAME THE FILES").as_deref(), Some("rename the files"));
}

#[test]
fn test_bare_phrase_matches_with_no_command() {
    let gate = WakeWordGate::enabled(true);
    assert_eq!(gate.match_in_transcript("hey perry").as_deref(), Some(""));
}

#[test]
fn test_non_matching_transcripts_return_nil() {
    let gate = WakeWordGate::enabled(true);
    assert_eq!(gate.match_in_transcript("what's the weather"), None);
    assert_eq!(gate.match_in_transcript("rename files hey perry"), None);
}

#[test]
fn test_normalization_strips_punctuation() {
    assert_eq!(WakeWordGate::normalized("Hey, Perry! It's me."), "hey perry it s me");
}
