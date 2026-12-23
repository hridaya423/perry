use perry_drivers::cua::window_state::{CuaToolOutput, CuaWindowState};
use serde_json::json;

fn state(elements: &[(&str, &str)]) -> CuaWindowState {
    let elements: Vec<_> =
        elements.iter().map(|(label, token)| json!({"label": label, "element_token": token})).collect();
    CuaToolOutput::new(&json!({"structuredContent": {"elements": elements}})).window_state().unwrap()
}

#[test]
fn test_an_exact_label_beats_a_longer_one_that_contains_it() {
    let window = state(&[("Save As…", "s1:1"), ("Save", "s1:2")]);
    assert_eq!(window.unique_token_matching("Save").as_deref(), Some("s1:2"));
}

#[test]
fn test_two_controls_with_the_same_label_are_ambiguous() {
    assert_eq!(state(&[("Close", "s1:1"), ("Close", "s1:2")]).unique_token_matching("Close"), None);
}

#[test]
fn test_a_partial_label_matches_only_when_it_is_the_only_one() {
    assert_eq!(state(&[("Export PDF…", "s1:3")]).unique_token_matching("Export").as_deref(), Some("s1:3"));
    assert_eq!(state(&[("Save As…", "s1:1"), ("Don’t Save", "s1:2")]).unique_token_matching("Save"), None);
}
