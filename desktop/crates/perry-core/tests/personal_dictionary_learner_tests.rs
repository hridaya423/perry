use std::collections::HashMap;

use perry_core::Date;
use perry_core::dictation_learning::learn;

fn t0() -> Date {
    Date::now()
}

#[test]
fn test_single_substitution_learned() {
    let t0 = t0();
    let learned = learn("meet wright at noon", "meet right at noon", t0, t0.adding(5.0));
    assert_eq!(learned, HashMap::from([("wright".to_string(), "right".to_string())]));
}

#[test]
fn test_multiple_substitutions_learned() {
    let t0 = t0();
    let learned = learn("their going to there house", "they're going to their house", t0, t0.adding(10.0));
    assert_eq!(learned.get("their").map(String::as_str), Some("they're"));
    assert_eq!(learned.get("there").map(String::as_str), Some("their"));
}

#[test]
fn test_after_window_learns_nothing() {
    let t0 = t0();
    assert!(learn("meet wright", "meet right", t0, t0.adding(21.0)).is_empty());
}

#[test]
fn test_unequal_counts_learn_nothing() {
    let t0 = t0();
    assert!(learn("meet wright at noon", "meet right there at noon", t0, t0.adding(5.0)).is_empty());
}

#[test]
fn test_casing_preserved() {
    let t0 = t0();
    let learned = learn("call michele", "call Michèle", t0, t0.adding(5.0));
    assert_eq!(learned.get("michele").map(String::as_str), Some("Michèle"));
}

#[test]
fn test_observation_exactly_at_window_end_is_learned() {
    let t0 = t0();
    let learned = learn("meet wright", "meet right", t0, t0.adding(20.0));
    assert_eq!(learned, HashMap::from([("wright".to_string(), "right".to_string())]));
}

#[test]
fn test_observation_before_insertion_learns_nothing() {
    let t0 = t0();
    assert!(learn("meet wright", "meet right", t0, t0.adding(-1.0)).is_empty());
}
